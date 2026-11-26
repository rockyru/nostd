#!/usr/bin/env python3
"""Generate and verify a deterministic CycloneDX 1.5 SBOM for nostd."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SBOM_PATH = ROOT / "docs" / "compliance" / "sbom.cdx.json"
CARGO_TOML = ROOT / "src-tauri" / "Cargo.toml"
PACKAGE_JSON = ROOT / "package.json"

PROHIBITED_RE = re.compile(r"\b(A?GPL|SSPL)(?:-[0-9.]+)?\b", re.IGNORECASE)
PERMISSIVE_FALLBACK_RE = re.compile(r"\b(MIT|Apache-2\.0)\b")


def find_cargo() -> str:
    cargo = shutil.which("cargo")
    if cargo:
        return cargo
    fallback = Path.home() / ".cargo" / "bin" / "cargo"
    if fallback.exists():
        return str(fallback)
    raise RuntimeError("cargo binary not found in PATH or ~/.cargo/bin/cargo")


def is_license_allowed(expr: str) -> bool:
    cleaned = expr.strip()
    if not cleaned or cleaned.upper() == "UNKNOWN":
        return False
    # Disjunctive license expressions with MIT or Apache-2.0 are allowed.
    if " OR " in cleaned and PERMISSIVE_FALLBACK_RE.search(cleaned):
        return True
    if PROHIBITED_RE.search(cleaned):
        return False
    return True


def collect_cargo_components() -> list[dict]:
    cargo = find_cargo()
    res = subprocess.run(
        [
            cargo,
            "metadata",
            "--manifest-path",
            str(CARGO_TOML),
            "--format-version",
            "1",
            "--locked",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    )
    meta = json.loads(res.stdout)
    components = []
    for pkg in meta.get("packages", []):
        if not pkg.get("source"):
            continue
        name = pkg["name"]
        version = pkg["version"]
        lic = (pkg.get("license") or "").strip() or "UNKNOWN"
        if not is_license_allowed(lic):
            raise ValueError(f"Disallowed or unknown Cargo license: {name}@{version} ({lic})")
        components.append(
            {
                "type": "library",
                "bom-ref": f"pkg:cargo/{name}@{version}",
                "name": name,
                "version": version,
                "purl": f"pkg:cargo/{name}@{version}",
                "licenses": [{"expression": lic}],
            }
        )
    components.sort(key=lambda c: (c["name"].lower(), c["version"]))
    return components


def collect_npm_direct_components() -> list[dict]:
    pkg_data = json.loads(PACKAGE_JSON.read_text(encoding="utf-8"))
    components = []
    for section, scope in (("dependencies", "required"), ("devDependencies", "optional")):
        deps = pkg_data.get(section, {})
        for name, spec in deps.items():
            nm_pkg = ROOT / "node_modules" / Path(*name.split("/")) / "package.json"
            version = spec
            lic = "UNKNOWN"
            if nm_pkg.exists():
                nm_data = json.loads(nm_pkg.read_text(encoding="utf-8"))
                version = str(nm_data.get("version") or spec)
                raw_lic = nm_data.get("license")
                if isinstance(raw_lic, str) and raw_lic.strip():
                    lic = raw_lic.strip()
            if not is_license_allowed(lic):
                raise ValueError(f"Disallowed or unknown npm license: {name}@{version} ({lic})")
            components.append(
                {
                    "type": "library",
                    "bom-ref": f"pkg:npm/{name}@{version}",
                    "name": name,
                    "version": version,
                    "scope": scope,
                    "purl": f"pkg:npm/{name}@{version}",
                    "licenses": [{"expression": lic}],
                }
            )
    components.sort(key=lambda c: (c["name"].lower(), c["version"]))
    return components


def build_sbom() -> dict:
    pkg_data = json.loads(PACKAGE_JSON.read_text(encoding="utf-8"))
    app_version = str(pkg_data.get("version", "0.1.0"))
    cargo_components = collect_cargo_components()
    npm_components = collect_npm_direct_components()
    all_components = cargo_components + npm_components

    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "bom-ref": f"pkg:generic/nostd@{app_version}",
                "name": "nostd",
                "version": app_version,
                "licenses": [{"expression": "Apache-2.0"}],
            },
            "tools": [
                {
                    "vendor": "nostd",
                    "name": "scripts/generate_sbom.py",
                    "version": "1.0.0",
                }
            ],
        },
        "components": all_components,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate or verify CycloneDX SBOM.")
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify license rules and ensure docs/compliance/sbom.cdx.json is up to date.",
    )
    args = parser.parse_args()

    sbom = build_sbom()
    rendered = json.dumps(sbom, indent=2) + "\n"

    if args.check:
        if not SBOM_PATH.exists():
            print(f"SBOM missing at {SBOM_PATH}", file=sys.stderr)
            return 1
        existing = SBOM_PATH.read_text(encoding="utf-8")
        if existing != rendered:
            print(
                f"SBOM at {SBOM_PATH} is stale. Run: python3 scripts/generate_sbom.py",
                file=sys.stderr,
            )
            return 1
        print(
            f"SBOM check passed ({len(sbom['components'])} components, 0 disallowed/unknown licenses)."
        )
        return 0

    SBOM_PATH.parent.mkdir(parents=True, exist_ok=True)
    SBOM_PATH.write_text(rendered, encoding="utf-8")
    print(f"Wrote {SBOM_PATH} ({len(sbom['components'])} components).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
