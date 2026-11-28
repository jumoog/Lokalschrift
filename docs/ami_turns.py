"""Turns the AMI corpus's annotations into the `person start end` files that `model_check measure` reads.

Usage, from a folder holding the unpacked annotations in `ann/`: python ami_turns.py IS1009a IS1009c ...
Writes turns/<meeting>.txt and words/<meeting>.txt, with AMI's public speaker codes. Standard library only.
"""
import glob
import os
import sys
import xml.etree.ElementTree as ET


def people(root, meeting):
    for row in root:
        if row.get('observation') == meeting:
            return {speaker.get('nxt_agent'): speaker.get('global_name') for speaker in row}
    raise SystemExit(f'{meeting} is not in meetings.xml')


def main(meetings):
    root = ET.parse('ann/corpusResources/meetings.xml').getroot()
    os.makedirs('turns', exist_ok=True)
    os.makedirs('words', exist_ok=True)
    for meeting in meetings:
        names = people(root, meeting)
        rows = []
        for path in glob.glob(f'ann/segments/{meeting}.*.segments.xml'):
            letter = os.path.basename(path).split('.')[1]
            for segment in ET.parse(path).getroot():
                start = segment.get('transcriber_start')
                end = segment.get('transcriber_end')
                if start and end and float(end) > float(start):
                    rows.append((float(start), float(end), names[letter]))
        rows.sort()
        with open(f'turns/{meeting}.txt', 'w') as out:
            for start, end, person in rows:
                out.write(f'{person} {start} {end}\n')
        print(meeting, len(rows), 'turns')
        words = []
        for path in glob.glob(f'ann/words/{meeting}.*.words.xml'):
            letter = os.path.basename(path).split('.')[1]
            for word in ET.parse(path).getroot():
                start = word.get('starttime')
                end = word.get('endtime')
                if word.tag == 'w' and word.get('punc') != 'true' and start and end:
                    words.append((float(start), float(end), names[letter]))
        words.sort()
        with open(f'words/{meeting}.txt', 'w') as out:
            for start, end, person in words:
                out.write(f'{person} {start} {end}\n')


if __name__ == '__main__':
    main(sys.argv[1:])
