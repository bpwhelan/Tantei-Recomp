"""Validate recomplauncher.json against the live schema and audit a release ZIP."""

import argparse
import json
import pathlib
import re
import urllib.request
import zipfile

import jsonschema

SCHEMA_URL = "https://recomplauncher.com/schema/recomplauncher.json"
REQUIRED_ZIP_ENTRIES = {
    "Tantei/Tantei.exe",
    "Tantei/recomplauncher.json",
    "Tantei/README.md",
    "Tantei/Tantei.cmd",
    "Tantei/native/LICENSE.txt",
    "Tantei/native/NOTICE.txt",
}
FORBIDDEN_EXTENSIONS = {
    ".dll",
    ".xci",
    ".nsp",
    ".nup",
    ".xcz",
    ".nsz",
    ".nca",
    ".tik",
    ".cert",
    ".keys",
    ".ini",
}
FORBIDDEN_SEGMENTS = {"exefs", "romfs", "games", "dumps", "tools"}


def fetch_schema(schema_path: pathlib.Path | None) -> dict:
    if schema_path is not None:
        return json.loads(schema_path.read_text(encoding="utf-8"))
    req = urllib.request.Request(
        SCHEMA_URL,
        headers={"User-Agent": "Tantei-Recomp-CI"},
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def validate_manifest(manifest_path: pathlib.Path, schema: dict) -> bytes:
    raw_bytes = manifest_path.read_bytes()
    doc = json.loads(raw_bytes.decode("utf-8"))
    jsonschema.validate(instance=doc, schema=schema)

    input_ids = {item["id"] for item in doc.get("inputs", [])}
    config_ids = {item.get("id", "main") for item in doc.get("config", [])}
    group_ids = {item["id"] for item in doc.get("groups", [])}

    for game in doc.get("games", []):
        if not re.match(r"^[a-z0-9]{1,16}$", game["id"]):
            raise SystemExit(f"Invalid games[].id: {game['id']!r}")
        for inp in game.get("inputs", []):
            if inp not in input_ids:
                raise SystemExit(f"Unknown input {inp!r} in game {game['id']!r}")

    for inp in doc.get("inputs", []):
        for fmt in inp.get("formats", []):
            for req in fmt.get("requires", []):
                if req not in input_ids:
                    raise SystemExit(f"Unknown requires {req!r} in input {inp['id']!r}")

    for arg in doc.get("prepare", {}).get("args", []):
        for tok in re.findall(r"\{input:([^}]+)\}", arg):
            if tok not in input_ids:
                raise SystemExit(f"Unknown prepare input placeholder: {tok!r}")

    for setting in doc.get("settings", []):
        target = setting.get("in", "main")
        if target != "args" and target not in config_ids:
            raise SystemExit(
                f"Unknown config target {target!r} in setting {setting['id']!r}"
            )
        group = setting.get("group")
        if group is not None and group not in group_ids:
            raise SystemExit(
                f"Unknown group {group!r} in setting {setting['id']!r}"
            )

    serialized = json.dumps(doc)
    for bad in ("{documents}", "{local}", "{config}", "{appdata}", "{home}", ".."):
        if bad in serialized:
            raise SystemExit(f"Forbidden path token {bad!r} in {manifest_path}")

    print(f"Manifest OK: {manifest_path}")
    return raw_bytes


def validate_zip(zip_path: pathlib.Path, expected_manifest: bytes) -> None:
    with zipfile.ZipFile(zip_path, "r") as zf:
        names = [info.filename for info in zf.infolist() if not info.is_dir()]
        name_set = set(names)

        missing = sorted(REQUIRED_ZIP_ENTRIES - name_set)
        if missing:
            raise SystemExit(f"Missing required entries in {zip_path}: {missing}")

        for name in names:
            parts = [p.lower() for p in pathlib.PurePosixPath(name).parts]
            if any(seg in FORBIDDEN_SEGMENTS for seg in parts):
                raise SystemExit(f"Forbidden directory in release ZIP: {name}")
            ext = pathlib.PurePosixPath(name).suffix.lower()
            if ext in FORBIDDEN_EXTENSIONS:
                raise SystemExit(f"Forbidden file type in release ZIP: {name}")

        zip_manifest = zf.read("Tantei/recomplauncher.json")
        if zip_manifest != expected_manifest:
            raise SystemExit(
                "Tantei/recomplauncher.json inside ZIP differs from repo root"
            )

        exe_info = zf.getinfo("Tantei/Tantei.exe")
        if exe_info.file_size < 100_000:
            raise SystemExit(
                f"Tantei/Tantei.exe looks unexpectedly small ({exe_info.file_size} bytes)"
            )

    print(f"Release ZIP OK ({len(names)} files): {zip_path}")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("manifest", type=pathlib.Path)
    parser.add_argument("--schema", type=pathlib.Path, default=None)
    parser.add_argument("--zip", type=pathlib.Path, default=None)
    args = parser.parse_args()

    schema = fetch_schema(args.schema)
    manifest_bytes = validate_manifest(args.manifest, schema)
    if args.zip is not None:
        validate_zip(args.zip, manifest_bytes)


if __name__ == "__main__":
    main()
