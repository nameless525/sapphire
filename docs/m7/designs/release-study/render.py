"""Regenerate the offline release calculator from the same live case data."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import pace
import study


def render():
    data = study.build()
    payload = {k:data[k] for k in ('calendars','review_plans','assignments','separated_assignments')}
    payload['historical'] = pace.build(buffered=True)['waves']
    payload['waves'] = [row for rate in study.qualification.PACES
                        for row in study.qualification.appointments(rate,details=False)['waves']]
    template = (HERE/'template.html').read_text(encoding='utf-8')
    placeholder = '/*generated*/null'
    body = json.dumps(payload, separators=(',',':'))
    if template.count(placeholder) != 1 or '<' in body:
        raise ValueError("unexpected template or data")
    return template.replace(placeholder,body)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check',action='store_true')
    path = HERE/'calculator.html'
    source = render()
    if parser.parse_args().check:
        if path.read_text(encoding='utf-8') != source:
            raise SystemExit("Calculator differs from the model. Regenerate with render.py.")
        print("Calculator matches live study and appointment summaries.")
    else:
        path.write_text(source,encoding='utf-8')
