#!/usr/bin/env python3
"""Inventory candidate images and fail closed on any critical vulnerability."""
import argparse
import json
from pathlib import Path
import subprocess


def scan(trivy, image, component, platform, output):
    suffix = component + "-" + platform.replace("/", "-")
    report = output / ("scan-" + suffix + ".json")
    sbom = output / ("sbom-" + suffix + ".spdx.json")
    common = [trivy, "image", "--timeout", "10m", "--platform", platform,
              "--scanners", "vuln"]
    subprocess.run(common + ["--format", "json", "--output", str(report), image], check=True)
    data = json.loads(report.read_text())
    # An empty successful output must not be mistaken for a clean scan.
    if not data.get("Results") or not data.get("Metadata", {}).get("OS", {}).get("Family"):
        raise RuntimeError("Image scan did not identify an operating system and inventory.")
    vulnerabilities = [v for result in data["Results"] for v in result.get("Vulnerabilities", [])]
    critical = [v for v in vulnerabilities if v.get("Severity") == "CRITICAL"]
    subprocess.run(common + ["--format", "spdx-json", "--output", str(sbom), image], check=True)
    inventory = json.loads(sbom.read_text())
    if not inventory.get("packages") or not inventory.get("spdxVersion"):
        raise RuntimeError("Software inventory is missing packages.")
    print(component, platform, "critical=" + str(len(critical)), flush=True)
    if critical:
        raise RuntimeError("Critical image vulnerabilities block publication; inspect the saved scan report.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trivy", default="trivy")
    parser.add_argument("--backend")
    parser.add_argument("--frontend")
    # The single image (ghcr.io/der-felix/ytmdl); its reports are named ytmdl.
    parser.add_argument("--all-in-one")
    parser.add_argument("--rust", help="the Rust v2 image, scanned on its own")
    parser.add_argument("--platform", required=True, choices=("linux/amd64", "linux/arm64"))
    parser.add_argument("--output", type=Path, default=Path("dist"))
    args = parser.parse_args()
    if args.rust:
        if args.backend or args.frontend or args.all_in_one:
            parser.error("--rust replaces the other images")
    elif not (args.backend and args.frontend):
        parser.error("give --backend and --frontend, or --rust")
    args.output.mkdir(parents=True, exist_ok=True)
    images = [("rust", args.rust)] if args.rust else [("backend", args.backend), ("frontend", args.frontend)]
    if args.all_in_one:
        images.append(("ytmdl", args.all_in_one))
    for component, image in images:
        scan(args.trivy, image, component, args.platform, args.output)
