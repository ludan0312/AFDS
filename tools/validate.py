"""Offline check for the P1-0 TOML subset only."""
import json
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = json.loads((ROOT / "protocol/schemas/bootstrap.json").read_bytes())


def validate(source):
    data = tomllib.loads(source)
    props = SCHEMA["properties"]
    if data.keys() - props.keys() or set(SCHEMA["required"]) - data.keys():
        raise ValueError("invalid fields")
    for key, spec in props.items():
        value = data.get(key, spec.get("default"))
        if type(value) is not int or value != spec.get("const", value):
            raise ValueError("invalid type or version")
        if not spec.get("minimum", value) <= value <= spec.get("maximum", value):
            raise ValueError("out of range")
        data[key] = value
    return data


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python tools/validate.py CONFIG")
    try:
        validate(Path(sys.argv[1]).read_text(encoding="utf-8"))
    except (OSError, ValueError, OverflowError):
        sys.exit("configuration rejected")
    print("configuration accepted")
