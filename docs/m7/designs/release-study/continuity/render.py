"""Regenerate the self-contained scenario explorer from rechecked model outputs."""
from pathlib import Path
import sys
import json

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
import study


def render(data):
    payload = dict(cases=data['production']['cases'], rows=[], risk=data['attendance'],
                   saturdays=data['weekend_loss_and_fit'],
                   staffing={k:v['read_days'] for k,v in data['rosters'].items()})
    for row in data['comparisons']:
        copy = row.copy()
        for key in ('weekday','allowance','single','protected','flex'):
            if key in row:
                copy[key] = [r['weeks'] for r in row[key]]
        payload['rows'].append(copy)
    text = (ROOT/'template.html').read_text()
    return text.replace('/*STUDY*/',json.dumps(payload,separators=(',',':')).replace('<','\\u003c'))


if __name__ == '__main__':
    html = render(study.build())
    dest = ROOT/'explorer.html'
    if '--check' in sys.argv:
        if html != dest.read_text():
            raise SystemExit('Rebuild the Continuity explorer')
        print('Explorer agrees with live schedules.')
    else:
        dest.write_text(html)

