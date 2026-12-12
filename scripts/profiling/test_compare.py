"""Check strict matched Off comparisons and explicit caller regression budgets portably."""

from copy import deepcopy
import random
import unittest

from compare import NOISE_FLOOR_MS, NOISE_FLOOR_PERCENT, change, compare_reports
from interaction_latency import matched_workload, value_hash
from perf_compare import DEFAULT_TRIALS, MINIMUM_TRIALS


def workload():
    manifest={'scenario':{'name':'warm-edit','photo_count':1,'quality':'quality','repeats':3,'rapid_edits':12,'pressure_bytes':128,'disk_cache_bytes':10_000_000_000,'memory_cache_bytes':1073741824},
              'inputs':[{'sha256':'raw-sha','settings':'camera-defaults','staged_source':'/one/photo'}],
              'hardware':{'system':'test','machine':'test-cpu','logical_cpus':8},
              'measurement':{'input_kind':'baseline','scenario_poll_ms':20}}
    geometry={'window_points':[1200,800],'viewport_points':[800,600],'pixels_per_point':2.}
    result={'geometry':geometry,'memory_cache_bytes':1073741824,'disk_cache':{'enabled':True,'max_bytes':10_000_000_000},'hardware':{'adapter':'Test GPU','backend':'Test','vendor':1,'device':2},'steps':[{'geometry':geometry,'action':'initial-selection','photos':[{'source':'/one/photo','settings':{'exposure':0.},'processing_quality':'quality','scale_divisor':8}]}]}
    return manifest,result


def report(values, build='one', trials=1):
    """A report of `trials` trials, each with one warm-edit step per value."""
    manifest,native=workload();key=matched_workload(manifest,native)
    trial={'mode':'off','input_kind':'baseline','passed':True,'timing_valid':True,
           'contention':{'checked':True,'uncontended':True},'workload_key':key,
           'steps':[{'action':'warm-edit','baseline_elapsed_ms':value} for value in values],
           'artifacts':{'binary':build,'binary_sha256':build+'-sha','source_tree_sha256':build+'-source',
                        'launch':build+'-launch','result':build+'-result','result_sha256':build+'-result-sha'}}
    return {'mode':'off','passed':True,'timing_valid':True,'trials_requested':trials,'workload_consistent':True,
            'workload_key':key,'trials':[{**deepcopy(trial),'workload_key':key} for _ in range(trials)]}


def trials(*per_trial):
    """A report with one trial per list of warm-edit values."""
    result=report(per_trial[0],trials=len(per_trial))
    for trial,values in zip(result['trials'],per_trial):
        trial['steps']=[{'action':'warm-edit','baseline_elapsed_ms':value} for value in values]
    return result


def cache_report():
    result = report([1])
    key = result['workload_key']
    key['descriptor']['scenario']['name'] = 'cache-workflow'
    key['descriptor']['cache_workflow_protocol'] = [{'action':'exposure-0', 'delta':0.125}]
    key['sha256'] = value_hash(key['descriptor'])
    actions = []
    for name in ['zoom-a-200', *[f'exposure-{index}' for index in range(4)]]:
        actions.append({'action':name,
                        'first_current_admissions':[{'photo':0, 'action_elapsed_ms':2}],
                        'first_current_observations':[{'photo':1, 'action_elapsed_ms':3}],
                        'foreground_on_admission_ms':[] if name == 'zoom-a-200' else [4],
                        'foreground_by_observation_ms':[],
                        'whole_current_admissions':[{'action_elapsed_ms':2.5}],
                        'behind_current_observed_ms':8})
    trial = result['trials'][0]
    trial['steps'] = [{'action':'initial-selection', 'baseline_elapsed_ms':10},
                      {'action':'cache-workflow', 'baseline_elapsed_ms':None}]
    trial['cache_workflow'] = {'actions':actions}
    return result


class CompareTests(unittest.TestCase):
    def test_cache_workflow_compares_milestones_not_a_scenario_total(self):
        before, after = cache_report(), cache_report()
        comparison = compare_reports(before, after)
        actions = {row['action']:row for row in comparison['actions']}
        self.assertEqual(len(actions), 21)
        self.assertEqual(actions['initial-selection']['median']['before_ms'], 10)
        self.assertEqual(actions['zoom-a-200/foreground']['median']['before_ms'], 3)
        self.assertEqual(actions['exposure-0/foreground']['median']['before_ms'], 4)
        self.assertEqual(actions['exposure-0/behind-observed']['median']['before_ms'], 8)
        for mutation in (lambda trial:trial['cache_workflow']['actions'].pop(),
                         lambda trial:trial['cache_workflow']['actions'][1].update(behind_current_observed_ms=float('nan')),
                         lambda trial:trial['cache_workflow']['actions'][1].update(foreground_on_admission_ms=[]),
                         lambda trial:trial['cache_workflow']['actions'][1].update(foreground_on_admission_ms=[1]),
                         lambda trial:trial['cache_workflow']['actions'][1].update(behind_current_observed_ms=-1),
                         lambda trial:trial['cache_workflow']['actions'][0].update(first_current_observations=[]),
                         lambda trial:trial.update(steps=trial['steps'][:1]),
                         lambda trial:trial.update(mode='wall')):
            broken = cache_report()
            mutation(broken['trials'][0])
            with self.assertRaises(ValueError):
                compare_reports(before, broken)

    def test_two_native_workflow_uses_distinct_zoom_and_workload_key(self):
        both = cache_report()
        key = both['workload_key']
        key['descriptor']['scenario']['native_photo_count'] = 2
        key['sha256'] = value_hash(key['descriptor'])
        workflow = both['trials'][0]['cache_workflow']
        workflow['native_photo_count'] = 2
        workflow['actions'][0]['action'] = 'zoom-both-200'
        actions = {row['action'] for row in compare_reports(both, both)['actions']}
        self.assertIn('zoom-both-200/behind-observed', actions)
        self.assertEqual(len(actions), 21)
        with self.assertRaisesRegex(ValueError, 'different workload'):
            compare_reports(cache_report(), both)
        workflow['actions'][0]['action'] = 'zoom-a-200'
        with self.assertRaisesRegex(ValueError, 'five latency actions'):
            compare_reports(both, both)

    def test_cache_protocol_is_matched_without_runtime_paths_or_revisions(self):
        manifest, native = workload()
        manifest['scenario']['name'] = 'cache-workflow'
        native['cache_workflow'] = {'rows':[{'event':'action', 'action':'fit-smart', 'elapsed_ms':3},
                                          {'event':'action', 'action':'exposure-0', 'delta':0.125, 'minimum_revision':7}]}
        key = matched_workload(manifest, native)
        pan = {'event':'drag-patch-current', 'processing_quality':'quality'}
        with_policy = deepcopy(native)
        with_policy['cache_workflow']['rows'].append(pan)
        self.assertNotEqual(key, matched_workload(manifest, with_policy))
        pan['processing_quality'] = 'speed'
        self.assertEqual(matched_workload(manifest, with_policy)['descriptor']['cache_workflow_pan_quality'], 'speed')
        changed = deepcopy(native)
        changed['cache_workflow']['rows'][1]['minimum_revision'] = 99
        manifest2 = deepcopy(manifest)
        manifest2['scenario']['native_photo_count'] = 2
        self.assertNotEqual(key, matched_workload(manifest2, native))
        self.assertEqual(key, matched_workload(manifest, changed))
        changed['cache_workflow']['rows'][1]['delta'] = -0.125
        self.assertNotEqual(key, matched_workload(manifest, changed))

    def test_effective_disk_policy_must_match_the_declared_workload(self):
        manifest,native=workload()
        self.assertTrue(matched_workload(manifest,native)['descriptor']['cache_policy_matches'])
        manifest['scenario']['disk_cache_bytes']=0
        mismatch=matched_workload(manifest,native)['descriptor']
        self.assertFalse(mismatch['cache_policy_matches'])
        self.assertFalse(mismatch['first_current_complete'])
        native['disk_cache']={'enabled':False,'max_bytes':0}
        self.assertTrue(matched_workload(manifest,native)['descriptor']['cache_policy_matches'])

    def test_key_ignores_family_cache_toggles_and_read_ahead_counts_each_version_saves(self):
        manifest,native=workload();earlier=deepcopy(native)
        earlier['disk_cache'].update(prefetch_behind=3,prefetch_ahead=7,classic=True,merrill=True,quattro=True)
        native['disk_cache'].update(families=['Merrill','Classic','Quattro'])
        self.assertEqual(matched_workload(manifest,earlier),matched_workload(manifest,native))
        native['disk_cache']['max_bytes']+=1
        self.assertNotEqual(matched_workload(manifest,earlier),matched_workload(manifest,native))

    def test_key_tracks_inputs_resolved_settings_hardware_and_config_not_staged_paths(self):
        manifest,native=workload();key=matched_workload(manifest,native)
        changed=deepcopy(manifest);actual=deepcopy(native)
        changed['inputs'][0]['staged_source']='/another/photo';actual['steps'][0]['photos'][0]['source']='/another/photo'
        self.assertEqual(key,matched_workload(changed,actual))
        for edit in (lambda m,n:m['inputs'][0].update(sha256='different'),
                     lambda m,n:m['inputs'][0].update(settings={'exposure':1.}),
                     lambda m,n:n['steps'][0]['photos'][0].update(settings={'exposure':1.}),
                     lambda m,n:m['hardware'].update(logical_cpus=16),
                     lambda m,n:n['hardware'].update(adapter='Different GPU'),
                     lambda m,n:n['geometry'].update(pixels_per_point=1.),
                     lambda m,n:m['scenario'].update(repeats=4)):
            changed=deepcopy(manifest);actual=deepcopy(native);edit(changed,actual)
            self.assertNotEqual(key,matched_workload(changed,actual))

    def test_missing_geometry_cannot_be_used_for_latency_comparison(self):
        candidate=report([10])
        candidate['workload_key']['descriptor']['geometry']=None
        candidate['workload_key']['sha256']=value_hash(candidate['workload_key']['descriptor'])
        with self.assertRaisesRegex(ValueError,'complete, consistent'):
            compare_reports(report([10]),candidate)

    def test_mismatched_input_keys_are_rejected(self):
        before=report([10]);after=report([10])
        after['workload_key']['descriptor']['inputs'][0]['sha256']='different'
        after['workload_key']['sha256']=value_hash(after['workload_key']['descriptor'])
        with self.assertRaisesRegex(ValueError,'different workload keys, differing in inputs'):
            compare_reports(before,after)

    def test_modes_contention_failed_or_incomplete_trials_are_rejected(self):
        edits=(lambda r:r.update(mode='wall'),lambda r:r['trials'][0].update(mode='gpu'),
               lambda r:r['trials'][0].update(timing_valid=False),
               lambda r:r['trials'][0]['contention'].update(uncontended=False),
               lambda r:r.update(passed=False),lambda r:r.update(trials_requested=2))
        for edit in edits:
            with self.subTest(edit=edit):
                candidate=report([10]);edit(candidate)
                with self.assertRaises(ValueError):compare_reports(report([10]),candidate)

    def test_mixed_trial_keys_are_rejected(self):
        candidate=report([10]);candidate['trials'][0]['workload_key']=deepcopy(candidate['workload_key'])
        candidate['trials'][0]['workload_key']['sha256']='different'
        with self.assertRaisesRegex(ValueError,'mixed workload'):
            compare_reports(report([10]),candidate)

    def test_regression_budget_and_action_override_preserve_build_identities(self):
        before=report([10,20,30]);after=report([12,24,36],'two')
        result=compare_reports(before,after,10.)
        self.assertFalse(result['passed'])
        self.assertAlmostEqual(result['actions'][0]['median']['delta_percent'],20.)
        self.assertFalse(result['actions'][0]['p95']['within_budget'])
        self.assertEqual(result['artifacts']['after'][0]['binary_sha256'],'two-sha')
        self.assertTrue(compare_reports(before,after,10.,{'warm-edit':25.})['passed'])

    def test_improvement_and_unbudgeted_deltas_have_no_invented_threshold(self):
        before=report([10,20,30]);after=report([8,16,24])
        self.assertTrue(compare_reports(before,after,0.)['passed'])
        result=compare_reports(before,after)
        self.assertIsNone(result['passed'])
        self.assertIsNone(result['actions'][0]['median']['within_budget'])
        self.assertAlmostEqual(result['actions'][0]['p95']['delta_percent'],-20.)
        with self.assertRaises(ValueError):compare_reports(before,after,action_budgets={'missing':5.})


class VerdictTests(unittest.TestCase):
    def test_a_shift_beyond_the_trial_noise_is_a_regression_or_an_improvement(self):
        before=[100,102,98,101,99,100]
        self.assertEqual(change(before,[value+40 for value in before])['verdict'],'regression')
        self.assertEqual(change(before,[value-40 for value in before])['verdict'],'improvement')
        self.assertEqual(change(before,before)['verdict'],'within noise')

    def test_noisy_trials_hide_a_shift_and_one_bad_trial_needs_more_trials(self):
        steady=[1000,1004,996,1002,998,1000]
        noisy=[1000,1200,800,1150,850,1000]
        shifted=[value+60 for value in steady]
        self.assertEqual(change(steady,shifted)['verdict'],'regression')
        self.assertEqual(change(noisy,[value+60 for value in noisy])['verdict'],'within noise')
        # Six trials on each side that overlap at all are within noise; more tolerate one slow trial.
        self.assertEqual(change(steady[:-1]+[5000],shifted)['verdict'],'within noise')
        steady10=steady+[1001,999,1003,997]
        self.assertEqual(change(steady10[:-1]+[5000],[value+60 for value in steady10])['verdict'],'regression')

    def test_changes_under_the_floors_are_within_noise(self):
        # Perfectly steady trials have no spread, so only the floors stand between them.
        self.assertEqual(change([1000]*6,[1025]*6)['verdict'],'within noise')
        self.assertEqual(change([1000]*6,[1035]*6)['verdict'],'regression')
        self.assertEqual(change([100]*6,[100+NOISE_FLOOR_MS-1]*6)['verdict'],'within noise')
        self.assertEqual(change([1000]*6,[1300]*6,floor=500)['verdict'],'within noise')

    def test_the_verdict_takes_each_trials_median_so_repeats_within_a_trial_do_not_narrow_it(self):
        # Many repeats per trial agree closely; the trials themselves differ.
        before=trials(*[[base]*5 for base in (100,140,60,130,70,100)])
        after=trials(*[[base+25]*5 for base in (100,140,60,130,70,100)])
        row=compare_reports(before,after)['actions'][0]
        self.assertEqual((row['before_samples'],row['trial_median']['before_ms']),(30,100))
        self.assertEqual(row['verdict'],'within noise')
        steady=trials(*[[100]*5]*6)
        slower=trials(*[[160]*5]*6)
        result=compare_reports(steady,slower)
        self.assertEqual((result['actions'][0]['verdict'],result['verdict']),('regression','regression'))
        self.assertEqual(compare_reports(steady,steady)['verdict'],'within noise')


class FalseRegressionTests(unittest.TestCase):
    """Identical builds, simulated without the floors, so the noise rule alone decides."""
    # The default comparison checks six actions: two in warm edit, four in cached switch.
    ACTIONS = 6
    RUNS = 3000

    def false_regression_rate(self, trial_values, trials):
        rng = random.Random(7)
        flagged = 0
        for _ in range(self.RUNS):
            verdicts = {change([trial_values(rng) for _ in range(trials)], [trial_values(rng) for _ in range(trials)],
                               floor_percent=0, floor=0)['verdict'] for _ in range(self.ACTIONS)}
            flagged += 'regression' in verdicts
        return flagged / self.RUNS

    def test_identical_builds_show_a_regression_in_at_most_about_one_default_run_in_a_hundred(self):
        shapes = {'normal': lambda rng: rng.gauss(100, 5),
                  'skewed': lambda rng: 100 * rng.lognormvariate(0, 0.3),
                  'one slow trial in ten': lambda rng: rng.gauss(100, 5) * (3 if rng.random() < 0.1 else 1)}
        for trials in (MINIMUM_TRIALS, DEFAULT_TRIALS, 10):
            for name, shape in shapes.items():
                with self.subTest(shape=name, trials=trials):
                    self.assertLessEqual(self.false_regression_rate(shape, trials), 0.012)

    def test_the_default_trials_find_a_clear_shift(self):
        rng = random.Random(3)
        # The default finds a shift of three times the trials' spread; six trials each find one of five.
        for trials, shift in ((DEFAULT_TRIALS, 15), (MINIMUM_TRIALS, 25)):
            found = sum(change([rng.gauss(100, 5) for _ in range(trials)],
                               [rng.gauss(100 + shift, 5) for _ in range(trials)],
                               floor_percent=0, floor=0)['verdict'] == 'regression' for _ in range(500))
            with self.subTest(trials=trials):
                self.assertGreater(found / 500, 0.9)

    def test_the_default_trials_tolerate_a_slow_trial_among_the_other_builds(self):
        steady = [1000 + offset for offset in (0, 4, -4, 2, -2, 1, -1, 3)][:DEFAULT_TRIALS]
        shifted = [value + 60 for value in steady]
        # The slow trial sits above four of the changed build's trials.
        self.assertEqual(change(steady[:-1] + [1060.5], shifted)['verdict'], 'regression')
        # One above all of them is too many overlapping pairs for eight; ten tolerate it.
        self.assertEqual(change(steady[:-1] + [5000], shifted)['verdict'], 'within noise')

    def test_a_tie_between_the_builds_counts_against_the_change(self):
        # One tied pair: the exact chance is 2 in 924, short of the significance.
        result = change([100, 101, 102, 103, 104, 110], [110, 120, 121, 122, 123, 124], floor_percent=0, floor=0)
        self.assertEqual(result['verdict'], 'within noise')

    def test_overlapping_trials_beyond_the_floors_are_within_noise(self):
        # The medians differ by 60 ms, past both floors, but the trials overlap, so the noise decides.
        before = [1000, 1100, 900, 1080, 940, 1010]
        after = [1060, 1160, 960, 1140, 1000, 1070]
        result = change(before, after)
        self.assertGreater(result['delta'], max(NOISE_FLOOR_MS, NOISE_FLOOR_PERCENT / 100 * result['before']))
        self.assertEqual(result['verdict'], 'within noise')


if __name__=='__main__':unittest.main()
