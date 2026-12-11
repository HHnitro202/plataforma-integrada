#!/usr/bin/env python3
"""Compare artifacts from the FIX-002 synthetic Chromium test."""
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile


def normalized_strings(data):
    root = ET.fromstring(data)
    texts = ["".join(cell.itertext()) for cell in root]
    for label in ("Gerado em (UTC)", "Versão da aplicação"):
        root[texts.index(label) + 1].find("{*}t").text = "[variable]"
    return ET.tostring(root)


def normalized_core(data):
    root = ET.fromstring(data)
    for name in ("created", "modified"):
        element = root.find(f"{{*}}{name}")
        if element is not None:
            element.text = "[variable]"
    return ET.tostring(root)


def compare_workbooks(before, after):
    normalizers = {
        "docProps/core.xml": normalized_core,
        "xl/sharedStrings.xml": normalized_strings,
    }
    with ZipFile(before) as old, ZipFile(after) as new:
        assert set(old.namelist()) == set(new.namelist())
        for name in old.namelist():
            normalize = normalizers.get(name, lambda data: data)
            assert normalize(old.read(name)) == normalize(new.read(name)), name


def main(evidence):
    for case in ("default", "zero", "precise", "elapsed"):
        before, after = (evidence / f"{mode}-{case}" for mode in ("baseline", "integrated"))
        assert before.with_suffix(".json").read_bytes() == after.with_suffix(".json").read_bytes()
        compare_workbooks(before.with_suffix(".xlsx"), after.with_suffix(".xlsx"))
        print(f"{case}: identical JSON and equivalent spreadsheet")
    compare_workbooks(evidence / "integrated-precise.xlsx", evidence / "integrated-text.xlsx")
    print("Textual and fractional rates: equivalent spreadsheet")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
