"""Check the workbook produced by the Excel COM experiment, including nested IDs."""
import argparse
from pathlib import Path
from zipfile import ZipFile

import thread_cases


def check(stage, path):
    with ZipFile(path) as archive:
        parts = {name: archive.read(name) for name in archive.namelist()}
        assert len(parts) == len(archive.namelist())
    missing = thread_cases.check(parts, stage, consumer=True)
    assert not missing, (stage, missing)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("stage", choices=thread_cases.MODES)
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    check(args.stage, args.path)
