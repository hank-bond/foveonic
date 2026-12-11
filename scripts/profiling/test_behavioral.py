"""Check behavioral matrix coverage, fixture validation and preserved results."""

from contextlib import redirect_stdout
import io
import json
import signal
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from behavioral import combine_coverage, report_coverage, run, run_scenario, select, stripe, validate


class BehavioralTests(unittest.TestCase):
    def test_subsets_are_explicit_and_misspelled_or_inapplicable_cases_fail(self):
        fixtures=[{'name':'m','family':'merrill'}, {'name':'c','family':'classic'}]
        cases=[{'name':'exposure','pointer':'/exposure'}, {'name':'speckle','pointer':'/speckle','families':['merrill']}]
        selected_fixtures, selected_cases, jobs=select(fixtures,cases,families=['merrill'],case_names=['speckle'],themes=['dark'])
        self.assertEqual([row['name'] for row in selected_fixtures],['m'])
        self.assertEqual([row['name'] for row in selected_cases],['speckle'])
        self.assertEqual([(f['name'],c['name'],theme) for f,c,theme in jobs],[('m','speckle','dark'),('m','speckle','dark')])
        with self.assertRaisesRegex(ValueError,'unknown or unavailable cases'):
            select(fixtures,cases,case_names=['typo'])
        with self.assertRaisesRegex(ValueError,'no applicable'):
            select(fixtures,cases,families=['classic'],case_names=['speckle'])

    def test_duplicate_fixture_or_case_names_are_rejected(self):
        fixtures=[{'name':'m','family':'merrill'}]
        cases=json.loads((Path(__file__).parent/'slider_cases.json').read_text())
        select(fixtures,cases)
        for duplicated in (lambda: select(fixtures*2,cases), lambda: select(fixtures,cases+cases[:1])):
            with self.assertRaisesRegex(ValueError,'must be unique'):
                duplicated()

    def test_observed_but_untested_controls_and_missing_families_are_visible(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); evidence=root/'trial-00/evidence';evidence.mkdir(parents=True)
            controls=[{'pointer':'/exposure','label':'Exposure','enabled':True,'visible':True},
                      {'pointer':'/tone/contrast','label':'Contrast','enabled':True,'visible':False}]
            (evidence/'slider-drag.json').write_text(json.dumps({'inventory':controls}))
            fixture=[{'name':'a','family':'merrill'}]
            result=[{'fixture':'a','family':'merrill','theme':'dark','pointer':'/exposure','passed':True,'directory':str(root)}]
            coverage=report_coverage(fixture,result)
            self.assertEqual(coverage['tested_controls'],1)
            self.assertEqual([row['pointer'] for row in coverage['observed_untested']],['/tone/contrast'])
            self.assertEqual(coverage['missing_families'],['classic','quattro','tiger'])
            self.assertFalse(coverage['complete_for_observed_controls'])

    def test_stripes_split_the_selection_by_fixture_and_theme_and_cover_it_once(self):
        fixtures=[{'name':'m','family':'merrill'}, {'name':'c','family':'classic'}]
        cases=[{'name':'exposure','pointer':'/exposure'}, {'name':'speckle','pointer':'/speckle','families':['merrill']}]
        jobs=select(fixtures,cases)[2]
        stripes=[stripe(jobs,index,4) for index in range(4)]
        pairs=[sorted({(f['name'],theme) for f,_,theme in part}) for part in stripes]
        self.assertEqual(pairs,[[('m','dark')],[('m','light')],[('c','dark')],[('c','light')]])
        self.assertEqual(sum(len(part) for part in stripes), len(jobs))
        # With fewer stripes, a stripe takes every countth pair.
        self.assertEqual(sorted({(f['name'],theme) for f,_,theme in stripe(jobs,0,3)}), [('c','light'),('m','dark')])
        # Every run of a pair stays in its stripe, so its session group is whole.
        self.assertEqual(len(stripes[0]), sum(1 for f,_,theme in jobs if (f['name'],theme)==('m','dark')))
        self.assertEqual(stripe(jobs,5,6), [])

    def test_the_coverage_of_stripes_combines_into_the_coverage_of_the_whole(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            fixtures=[{'name':name,'family':family} for name,family in
                      (('m','merrill'),('c','classic'),('q','quattro'),('t','tiger'))]
            results=[]
            for fixture in fixtures:
                for quality in ('quality','speed'):
                    directory=root/fixture['name']/quality; evidence=directory/'trial-00/evidence'; evidence.mkdir(parents=True)
                    (evidence/'slider-drag.json').write_text(json.dumps({'inventory':[
                        {'pointer':'/exposure','label':'Exposure','enabled':True,'visible':True}]}))
                    results.append({'fixture':fixture['name'],'family':fixture['family'],'theme':'dark','pointer':'/exposure',
                                    'processing_quality':quality,'passed':True,'directory':str(directory)})
            whole=report_coverage(fixtures,results)
            self.assertTrue(whole['complete_for_observed_controls'])
            parts=[report_coverage(fixtures,[row for row in results if row['fixture']==name]) for name in 'mcqt']
            self.assertFalse(any(part['complete_for_observed_controls'] for part in parts))
            combined=json.loads(json.dumps(combine_coverage(json.loads(json.dumps(parts)))))
            self.assertEqual({key:value for key,value in combined.items() if key!='facts'},
                             {key:value for key,value in json.loads(json.dumps(whole)).items() if key!='facts'})
            with self.assertRaisesRegex(ValueError,'same fixtures'):
                combine_coverage([parts[0], report_coverage(fixtures[:1],results[:1])])

    def test_matrix_runs_declared_themes_and_preserves_per_case_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); binary=root/'app';binary.write_bytes(b'app')
            sources=[root/'a.x3f',root/'b.x3f']
            for path in sources:path.write_bytes(b'raw')
            fixtures=[{'name':'merrill-pair','family':'merrill','sources':list(map(str,sources))}]
            cases=[{'name':'exposure','pointer':'/exposure','section':'Tone','recipes':[{'exposure':1},{'exposure':-1}]}]
            renderer=root/'renderer';renderer.write_bytes(b'renderer')
            commands=[]
            def fake_run(cmd, log):
                commands.append(cmd)
                out=Path(cmd[cmd.index('--directory')+1]); evidence=out/'trial-00/evidence';evidence.mkdir(parents=True)
                (evidence/'scenario-result.json').write_text('{"passed":true}')
                (evidence/'slider-drag.json').write_text(json.dumps({'inventory':[{'pointer':'/exposure','label':'Exposure','enabled':True,'visible':True}]}))
                return 0
            with patch('behavioral.run_scenario',side_effect=fake_run), redirect_stdout(io.StringIO()):
                report=run(binary,fixtures,cases,root/'result',compare_images=renderer,clean_start=True)
            self.assertTrue(report['passed']);self.assertEqual(len(report['results']),4)
            self.assertTrue(all(cmd[cmd.index('--compare-images')+1] == str(renderer.resolve()) for cmd in commands))
            self.assertEqual({row['theme'] for row in report['results']},{'dark','light'})
            self.assertEqual({row['processing_quality'] for row in report['results']},{'quality','speed'})
            self.assertEqual({cmd[cmd.index('--quality')+1] for cmd in commands},{'quality','speed'})
            stored=json.loads((root/'result'/'merrill-pair--exposure--dark--quality-inputs.json').read_text())
            self.assertEqual([item['settings']['exposure'] for item in stored],[1,-1])
            self.assertFalse(report['coverage']['complete_for_observed_controls'])
            self.assertEqual(report['coverage'], report_coverage(fixtures, report['results']))

    def test_incremental_coverage_reads_each_drag_evidence_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); binary=root/'app'; binary.write_bytes(b'app')
            sources=[root/'a.x3f', root/'b.x3f']
            for path in sources: path.write_bytes(b'raw')
            fixtures=[{'name':'merrill-pair','family':'merrill','sources':list(map(str,sources))}]
            cases=[{'name':'exposure','pointer':'/exposure','section':'Tone','recipes':[{'exposure':1},{'exposure':-1}]}]
            renderer=root/'renderer'; renderer.write_bytes(b'renderer')
            reads=[]
            real_read_text=Path.read_text
            def track_read(path, *args, **kwargs):
                if path.name=='slider-drag.json': reads.append(path)
                return real_read_text(path, *args, **kwargs)
            def fake_run(cmd, log):
                out=Path(cmd[cmd.index('--directory')+1]); evidence=out/'trial-00/evidence'; evidence.mkdir(parents=True)
                (evidence/'scenario-result.json').write_text('{"passed":true}')
                (evidence/'slider-drag.json').write_text(json.dumps({'inventory':[{'pointer':'/exposure','label':'Exposure','enabled':True,'visible':True}]}))
                return 0
            with patch('behavioral.run_scenario', side_effect=fake_run), patch.object(Path, 'read_text', track_read), redirect_stdout(io.StringIO()):
                report=run(binary, fixtures, cases, root/'result', compare_images=renderer, clean_start=True)
            self.assertEqual(len(reads), len(report['results']))
            self.assertEqual(report['coverage'], report_coverage(fixtures, report['results']))

    def test_concurrent_clean_start_rerun_preserves_parallel_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); binary=root/'app'; binary.write_bytes(b'app')
            renderer=root/'renderer'; renderer.write_bytes(b'renderer')
            sources=[root/'a.x3f', root/'b.x3f']
            for path in sources: path.write_bytes(b'raw')
            fixtures=[{'name':'pair','family':'classic','worker_memory_mb':2048,'sources':list(map(str,sources))}]
            cases=[{'name':'exposure','pointer':'/exposure','section':'Tone','themes':['dark'],
                    'processing_qualities':['quality','speed'],'recipes':[{'exposure':1},{'exposure':-1}]}]
            passed_case=root/'passed-case'; failed_case=root/'failed-case'
            for directory, passed in ((passed_case, True), (failed_case, False)):
                evidence=directory/'trial-00/evidence'; evidence.mkdir(parents=True)
                (evidence/'scenario-result.json').write_text(json.dumps({'passed':passed}))
                (evidence/'slider-drag.json').write_text(json.dumps({'inventory':[
                    {'pointer':'/exposure','label':'Exposure','enabled':True,'visible':True}]}))
            passed_row={'fixture':'pair','family':'classic','theme':'dark','case':'exposure',
                        'pointer':'/exposure','processing_quality':'quality','directory':str(passed_case),'passed':True,'failure':None}
            failed_row={'fixture':'pair','family':'classic','theme':'dark','case':'exposure',
                        'pointer':'/exposure','processing_quality':'speed','directory':str(failed_case),'passed':False,'failure':'boom'}
            group_report=root/'failed-group-report.json'
            group_report.write_text(json.dumps({'results':[failed_row]}))
            expected_coverage=report_coverage(fixtures, [passed_row])
            def fake_parallel(_binary, _renderer, _groups, _guards, _dir, _workers, _budget, report, _cache, **_kw):
                report.update(passed=False, results=[passed_row], coverage=expected_coverage,
                              worker_groups=[{'id':'g-fail','outcome':'failed','report':str(group_report)}])
                return report
            def fake_rerun(cmd, _log):
                out=Path(cmd[cmd.index('--directory')+1]); evidence=out/'trial-00/evidence'; evidence.mkdir(parents=True)
                (evidence/'scenario-result.json').write_text(json.dumps({'passed':True}))
                return 0
            with patch('correctness_workers.validate_options', return_value=[2048, 2048]), \
                 patch('correctness_workers.run_parallel', side_effect=fake_parallel), \
                 patch('behavioral.run_scenario', side_effect=fake_rerun), \
                 redirect_stdout(io.StringIO()):
                report=run(binary, fixtures, cases, root/'result', compare_images=renderer,
                           workers=2, memory_budget_mb=4096)
            self.assertEqual(len(report['clean_start_reruns']), 1)
            self.assertEqual(report['coverage'], expected_coverage)
            on_disk=json.loads((root/'result'/'behavioral-report.json').read_text())
            self.assertEqual(on_disk['coverage'], json.loads(json.dumps(expected_coverage)))

    def test_interrupt_is_forwarded_and_child_is_reaped(self):
        child = unittest.mock.Mock()
        child.wait.side_effect = [KeyboardInterrupt(), 130]
        child.poll.return_value = None
        with patch('behavioral.subprocess.Popen', return_value=child):
            with self.assertRaises(KeyboardInterrupt):
                run_scenario(['scenario'], io.StringIO())
        child.send_signal.assert_called_once_with(signal.SIGINT)
        self.assertEqual(child.wait.call_count, 2)
        child.wait.assert_called_with(timeout=20)
        child.kill.assert_not_called()

    def test_unresponsive_scenario_is_killed_and_reaped(self):
        child = unittest.mock.Mock()
        child.wait.side_effect = [KeyboardInterrupt(), subprocess.TimeoutExpired('scenario', 20), -9]
        child.poll.return_value = None
        with patch('behavioral.subprocess.Popen', return_value=child):
            with self.assertRaises(KeyboardInterrupt):
                run_scenario(['scenario'], io.StringIO())
        child.send_signal.assert_called_once_with(signal.SIGINT)
        child.kill.assert_called_once_with()
        self.assertEqual(child.wait.call_count, 3)

    def test_fixture_and_recipe_problems_are_rejected_before_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);a=root/'a';b=root/'b';a.write_bytes(b'a');b.write_bytes(b'b')
            fixture=[{'name':'pair','family':'classic','sources':[str(a),str(b)]}]
            case=[{'name':'x','pointer':'/exposure','section':'Tone','recipes':[{}]}]
            with self.assertRaisesRegex(ValueError,'recipes must match'):
                validate(fixture,case)
            with self.assertRaisesRegex(ValueError,'distinct source paths'):
                validate([{**fixture[0],'sources':[str(a),str(a)]}],[])

    def test_invalid_case_memory_hint_fails_before_staging_even_with_global_guard(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            first, second = root / 'first', root / 'second'
            first.write_bytes(b'first'); second.write_bytes(b'second')
            fixture = {'name': 'pair', 'family': 'classic', 'sources': [str(first), str(second)]}
            for hints in ({'unknown': 8192}, {'quattro': True}, []):
                case = {'name': 'x', 'pointer': '/exposure', 'section': 'Tone', 'recipes': [{}, {}],
                        'worker_memory_mb_by_family': hints}
                with self.subTest(hints=hints), patch('behavioral.subprocess.Popen') as launch:
                    with self.assertRaises(ValueError):
                        run(first, [fixture], [case], root / 'output', max_memory_mb=8192,
                            compare_images=second, workers=2, memory_budget_mb=16384)
                    launch.assert_not_called()
                    self.assertFalse((root / 'output').exists())

    def test_command_requires_a_subset_or_full_and_list_does_not_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            fixtures=root/'fixtures.json';cases=root/'cases.json'
            fixtures.write_text(json.dumps([{'name':'m','family':'merrill','sources':['a','b']}]))
            cases.write_text(json.dumps([{'name':'exposure','pointer':'/exposure','section':'Tone','recipes':[{},{}]}]))
            command=[sys.executable,str(Path(__file__).with_name('behavioral.py')),'--fixtures',str(fixtures),'--cases',str(cases)]
            missing=subprocess.run(command,capture_output=True,text=True)
            self.assertNotEqual(missing.returncode,0)
            self.assertIn('choose subset selectors',missing.stderr)
            listed=subprocess.run(command+['--list','--case','exposure','--theme','dark'],capture_output=True,text=True)
            self.assertEqual(listed.returncode,0)
            self.assertEqual(json.loads(listed.stdout)['count'],2)


if __name__=='__main__':
    unittest.main()
