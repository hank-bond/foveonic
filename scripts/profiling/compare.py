"""Compare matched, uncontended native Off reports: a verdict from the trials' separation and fixed floors, and explicit optional regression budgets."""

import argparse
import functools
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import statistics

from trace_analysis import distribution
from interaction_latency import geometry_identity, value_hash
from cache_workflow import latency_samples

# A change counts only when the two builds' trials are separated beyond chance: a one-sided exact
# rank test (Mann-Whitney) of their per-trial values must give at most this probability that unchanged
# builds would be as far apart. It assumes nothing about the trials' distribution, so the rate holds for
# skewed or occasionally slow trials too. Across about six actions, as the catalog's default comparison
# checks, this keeps a false regression to about one comparison in 110 or fewer. With six trials each,
# only trials that do not overlap at all pass it (chance 1 in 924); with eight, five overlapping pairs.
SIGNIFICANCE = 0.0015
# Spread within one session misses slower drift between trials and sessions, so a change must also
# exceed this share of the before median. Identical builds on a quiet timing host agreed within
# about 1.3%; twice that, rounded up, leaves room for the host's day-to-day state.
NOISE_FLOOR_PERCENT = 3
# Scenario milestones are seen on UI frames, which the scenario repaints at least every 20 ms
# (`scenario_poll_ms`), so a smaller change in a duration can be the phase of that observation.
NOISE_FLOOR_MS = 20
VERDICTS = ('regression', 'improvement', 'within noise')


@functools.cache
def rank_sum_counts(n, m):
    """How many orderings of n values among m others put each number of (value, other) pairs with the
    value above: the null distribution of the Mann-Whitney U statistic."""
    if n == 0 or m == 0:
        return (1,)
    # The largest of all n + m values is either one of the n, above all m others, or one of the m.
    counts = [0] * (n * m + 1)
    for u, count in enumerate(rank_sum_counts(n - 1, m)):
        counts[u + m] += count
    for u, count in enumerate(rank_sum_counts(n, m - 1)):
        counts[u] += count
    return tuple(counts)


def chance_at_least(slower, faster):
    """The probability, were both sets drawn alike, that `slower` would sit at least this far above
    `faster`, by an exact one-sided rank test. A tie counts against the change, so it never passes on
    one, as frame-quantized milestones make likely."""
    u = sum(a > b for a in slower for b in faster)
    counts = rank_sum_counts(len(slower), len(faster))
    return sum(counts[u:]) / sum(counts)


def change(before, after, floor_percent=NOISE_FLOOR_PERCENT, floor=NOISE_FLOOR_MS):
    """The change between the medians of two sets of per-trial values, the floor it must exceed, the
    chance of trials this far apart from unchanged builds in each direction, and the verdict."""
    old, new = statistics.median(before), statistics.median(after)
    delta, smallest = new - old, max(floor_percent / 100 * old, floor)
    slower, faster = chance_at_least(after, before), chance_at_least(before, after)
    verdict = ('regression' if delta > smallest and slower <= SIGNIFICANCE else
               'improvement' if delta < -smallest and faster <= SIGNIFICANCE else 'within noise')
    return {'before': old, 'after': new, 'delta': delta, 'floor': smallest, 'chance_slower': slower,
            'chance_faster': faster, 'verdict': verdict}


def overall(verdicts):
    """A regression anywhere outweighs an improvement elsewhere."""
    return next((verdict for verdict in VERDICTS if verdict in verdicts), 'within noise')


def baseline_samples(report):
    if report.get('mode') != 'off':
        raise ValueError('comparison requires mode Off reports')
    trials=report.get('trials',[])
    if (report.get('passed') is not True or report.get('timing_valid') is not True or
            not trials or len(trials)!=report.get('trials_requested')):
        raise ValueError('comparison requires complete behavioral success and valid timing for every trial')
    key=report.get('workload_key')
    if (not key or report.get('workload_consistent') is not True or
            value_hash(key['descriptor'])!=key['sha256'] or
            key['descriptor'].get('first_current_complete') is not True or
            geometry_identity(key['descriptor'].get('geometry',{})) is None or
            not key['descriptor'].get('geometry_complete') or
            not key['descriptor'].get('hardware',{}).get('application')):
        raise ValueError('report lacks a complete, consistent matched workload key')
    # Each action's samples, one list per trial.
    samples=defaultdict(list)
    action_counts=None
    for trial in trials:
        contention=trial.get('contention',{})
        if (trial.get('mode')!='off' or trial.get('input_kind')!='baseline' or
                trial.get('passed') is not True or trial.get('timing_valid') is not True or
                contention.get('checked') is not True or contention.get('uncontended') is not True):
            raise ValueError('each Off trial must have successful behavior and checked, uncontended timing')
        if trial.get('workload_key')!=key:
            raise ValueError('report contains mixed workload keys')
        counts=Counter();values=defaultdict(list)
        if key['descriptor'].get('scenario', {}).get('name') == 'cache-workflow':
            names = [step.get('action') for step in trial['steps']]
            if names.count('cache-workflow') != 1 or names.count('initial-selection') != 1:
                raise ValueError('cache workflow trial needs initial selection and exactly one workflow step')
        for step in trial['steps']:
            action=step['action'];value=step.get('baseline_elapsed_ms')
            if action == 'cache-workflow' and key['descriptor'].get('scenario', {}).get('name') == 'cache-workflow':
                for milestone, duration in latency_samples(trial.get('cache_workflow')).items():
                    counts[milestone] += 1
                    values[milestone].append(duration)
                continue
            if not isinstance(value,(int,float)) or isinstance(value,bool) or not math.isfinite(value) or value<0:
                raise ValueError('every baseline step needs a finite nonnegative elapsed duration')
            counts[action]+=1;values[action].append(value)
        if not counts or (action_counts is not None and counts!=action_counts):
            raise ValueError('trials contain incomplete or inconsistent action groups')
        action_counts=counts
        for action,trial_values in values.items():
            samples[action].append(trial_values)
    return samples,action_counts


def compare_reports(before, after, default_budget=None, action_budgets=None):
    budgets=action_budgets or {}
    if any(not math.isfinite(value) or value<0 for value in [*budgets.values(),*([default_budget] if default_budget is not None else [])]):
        raise ValueError('regression budgets must be finite nonnegative percentages')
    left,left_counts=baseline_samples(before);right,right_counts=baseline_samples(after)
    if before['workload_key']!=after['workload_key']:
        left_key,right_key=before['workload_key']['descriptor'],after['workload_key']['descriptor']
        differing=sorted(name for name in left_key.keys()|right_key.keys() if left_key.get(name)!=right_key.get(name))
        raise ValueError('baseline and candidate have different workload keys, differing in '+', '.join(differing))
    if left_counts!=right_counts:
        raise ValueError('baseline and candidate have different action groups')
    if budgets.keys()-left.keys():
        raise ValueError('a supplied action budget does not match a measured action')
    actions=[]
    decisions=[]
    for action in sorted(left):
        baseline=distribution([value for trial in left[action] for value in trial])
        candidate=distribution([value for trial in right[action] for value in trial])
        budget=budgets.get(action,default_budget)
        metrics={}
        for name in ('median','p95'):
            old,new=baseline[name],candidate[name]
            within=None if budget is None else new<=old*(1+budget/100)
            if within is not None:decisions.append(within)
            metrics[name]={'before_ms':old,'after_ms':new,'delta_ms':new-old,
                           'delta_percent':100*(new-old)/old if old else (0. if new==0 else None),
                           'within_budget':within}
        # Trials are independent; the samples of one trial are not, so the verdict uses each trial's median.
        typical=change([statistics.median(trial) for trial in left[action]],
                       [statistics.median(trial) for trial in right[action]])
        actions.append({'action':action,'before_samples':baseline['count'],'after_samples':candidate['count'],
                        'max_regression_percent':budget,**metrics,
                        'trial_median':{**{key+'_ms':typical[key] for key in ('before','after','delta','floor')},
                                        **{key:typical[key] for key in ('chance_slower','chance_faster')}},
                        'verdict':typical['verdict']})
    return {'schema_version':1,'input_kind':'native-off-comparison','workload_key':before['workload_key'],
            'passed':all(decisions) if decisions else None,
            'verdict':overall({row['verdict'] for row in actions}),'actions':actions,
            'artifacts':{'before':[trial['artifacts'] for trial in before['trials']],
                         'after':[trial['artifacts'] for trial in after['trials']]},
            'limits':['Budgets are caller-supplied. Without a budget this command reports deltas without a pass/fail threshold.',
                      'A verdict needs the median of per-trial medians to move past fixed floors and the trials to be separated by an exact one-sided rank test at the stated significance; it covers these builds on this host only.',
                      'Median and nearest-rank p95 describe these samples, not statistical significance.',
                      'Workload matching includes recorded host, application GPU, window/viewport geometry and pixel density.',
                      'Controlled-delivery journeys include intentional harness waiting and are not natural rendering throughput measurements.',
                      'Cache-workflow photo and Whole milestones are observed readiness, not physical presentation; zoom foreground is the later photo milestone.']}


def report_identity(path):
    return {'path':str(path.resolve()),'sha256':hashlib.sha256(path.read_bytes()).hexdigest()}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('before',type=Path)
    parser.add_argument('after',type=Path)
    parser.add_argument('--max-regression-percent',type=float,help='explicit budget applied to median and p95 of every action')
    parser.add_argument('--budget',action='append',default=[],metavar='ACTION=PERCENT',help='override the budget for one measured action')
    parser.add_argument('--output',type=Path,help='new comparison JSON file; stdout is always emitted')
    args=parser.parse_args()
    try:
        budgets={}
        for item in args.budget:
            action,separator,value=item.partition('=')
            if not separator or not action or action in budgets:raise ValueError('budgets must be distinct ACTION=PERCENT assignments')
            budgets[action]=float(value)
        result=compare_reports(json.loads(args.before.read_text()),json.loads(args.after.read_text()),args.max_regression_percent,budgets)
        result['reports']={'before':report_identity(args.before),'after':report_identity(args.after)}
        text=json.dumps(result,indent=2,allow_nan=False)+'\n'
        if args.output:
            with args.output.open('x') as output:output.write(text)
    except (ValueError,KeyError,OSError) as error:
        parser.exit(1,str(error)+'\n')
    print(text,end='')
    if result['passed'] is False:raise SystemExit(1)


if __name__=='__main__':main()
