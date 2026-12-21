#!/usr/bin/env python3
"""Derive the portable local Cargo resolution closure; never contact a build host."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SCHEMA = "cyb/build-siblings/v1"
SAFE_REPO = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*\Z")


def closure(metadata, root, manifest):
    """Include workspace resolution inputs, not just one target's active code.

    Cargo resolves all workspace members and reads optional/development path
    manifests too. Keep every local package and declared local path dependency
    from its unfiltered metadata, preserving sibling layout at repo granularity.
    """
    root = Path(root).resolve(strict=True)
    manifest = Path(manifest).resolve(strict=True)
    repositories, manifests = set(), set()

    def retain(path):
        lexical = Path(os.path.abspath(path))
        resolved = lexical.resolve(strict=True)
        relative = resolved.relative_to(root)
        lexical_relative = lexical.relative_to(root)
        if resolved != lexical:
            raise ValueError(f"symlinked dependency is not portable: {path}")
        if len(relative.parts) < 2 or not SAFE_REPO.fullmatch(relative.parts[0]):
            raise ValueError(f"dependency must be inside a named workspace repo: {path}")
        if relative.parts[0] != lexical_relative.parts[0]:
            raise ValueError(f"dependency changes repository through symlink: {path}")
        if not resolved.is_file() or resolved.name != "Cargo.toml":
            raise ValueError(f"dependency manifest is missing: {path}")
        repositories.add(relative.parts[0])
        manifests.add(relative.as_posix())

    if metadata.get("version") != 1 or not isinstance(metadata.get("packages"), list):
        raise ValueError("unsupported Cargo metadata schema")
    if Path(metadata["workspace_root"]).resolve(strict=True) != manifest.parent:
        raise ValueError("metadata belongs to a different Cargo workspace")
    retain(manifest)
    packages = []
    for package in metadata["packages"]:
        if package.get("source") is not None:
            continue
        retain(package["manifest_path"])
        packages.append({"name": package["name"], "version": package["version"],
                         "manifest": Path(package["manifest_path"]).resolve().relative_to(root).as_posix()})
        for dependency in package.get("dependencies", []):
            if dependency.get("path"):
                retain(Path(dependency["path"]) / "Cargo.toml")
    if not packages:
        raise ValueError("Cargo metadata contains no local packages")
    return {"schema": SCHEMA, "scope": "workspace-local-resolution-inputs",
            "workspace_manifest": manifest.relative_to(root).as_posix(),
            "repositories": sorted(repositories), "manifests": sorted(manifests),
            "packages": sorted(packages, key=lambda p: p["manifest"]),
            "cargo_metadata": ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"]}


def read_metadata(manifest):
    # Use the workspace's Nu/Rust environment. Both expression and argv are
    # fixed; user paths are supplied only as cwd and are never shell source.
    nu = shutil.which("nu")
    if not nu:
        raise ValueError("nu is required for cargo metadata")
    result = subprocess.run([nu, "-c", "cargo metadata --format-version 1 --locked --offline"],
                            cwd=manifest.parent, stdout=subprocess.PIPE, check=True)
    return json.loads(result.stdout)


class ClosureTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.manifest = self.make_manifest("cyb")
        self.dependency = self.make_manifest("neuron/engine")
        self.optional = self.make_manifest("soft3/rs")
        self.metadata = {"version": 1, "workspace_root": str(self.manifest.parent),
                         "packages": [{"name": "cy", "version": "0.1.0", "source": None,
                                       "manifest_path": str(self.manifest),
                                       "dependencies": [{"path": str(self.dependency.parent)},
                                                        {"path": str(self.optional.parent), "optional": True}]},
                                      {"name": "neuron-engine", "version": "0.1.0", "source": None,
                                       "manifest_path": str(self.dependency)},
                                      {"name": "registry-crate", "version": "1", "source": "registry+x",
                                       "manifest_path": "/outside/registry/Cargo.toml"}]}

    def make_manifest(self, directory):
        path = self.root / directory / "Cargo.toml"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("[package]\nname='fixture'\nversion='0.1.0'\n")
        return path

    def test_local_optional_and_nested_closure_is_sorted_and_deduplicated(self):
        got = closure(self.metadata, self.root, self.manifest)
        self.assertEqual(got["repositories"], ["cyb", "neuron", "soft3"])
        self.assertEqual(len(got["manifests"]), 3)
        self.assertEqual(len(got["packages"]), 2)

    def test_outside_workspace_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "Cargo.toml"
            path.touch()
            self.metadata["packages"][0]["dependencies"][0]["path"] = str(path.parent)
            with self.assertRaises(ValueError):
                closure(self.metadata, self.root, self.manifest)

    def test_symlink_dependency_refused_even_if_inside_workspace(self):
        link = self.root / "alias"
        link.symlink_to(self.dependency.parent, target_is_directory=True)
        self.metadata["packages"][0]["dependencies"][0]["path"] = str(link)
        with self.assertRaisesRegex(ValueError, "symlinked dependency"):
            closure(self.metadata, self.root, self.manifest)

    def test_missing_manifest_refused(self):
        self.optional.unlink()
        with self.assertRaises(FileNotFoundError):
            closure(self.metadata, self.root, self.manifest)

    def test_other_workspace_refused(self):
        self.metadata["workspace_root"] = str(self.dependency.parent)
        with self.assertRaisesRegex(ValueError, "different Cargo workspace"):
            closure(self.metadata, self.root, self.manifest)

    def test_unsafe_repo_name_refused(self):
        path = self.make_manifest("bad repo")
        self.metadata["packages"][0]["dependencies"][0]["path"] = str(path.parent)
        with self.assertRaisesRegex(ValueError, "named workspace repo"):
            closure(self.metadata, self.root, self.manifest)

    def test_remote_build_body_propagates_compiler_failure_locally(self):
        script = Path(__file__).with_name("build-node.sh").read_text()
        body = script.split("<<'REMOTE_SCRIPT'\n", 1)[1].split("\nREMOTE_SCRIPT", 1)[0]
        (self.root / "run/sources/cyb").mkdir(parents=True)
        cargo = self.root / ".cargo/bin/cargo"
        cargo.parent.mkdir(parents=True)
        cargo.write_text("#!/bin/sh\nprintf 'intentional compiler failure\\n' >&2\nexit 45\n")
        cargo.chmod(0o755)
        result = subprocess.run(["/bin/bash", "-se", "--", "run", "0.0.0", "all"],
                                input=body, text=True, capture_output=True,
                                env={**os.environ, "HOME": str(self.root)})
        self.assertEqual(result.returncode, 45)
        self.assertIn("intentional compiler failure", result.stderr)
        self.assertFalse((self.root / "run/artifacts").exists())

    def test_invalid_remote_arguments_fail_before_metadata_or_transport(self):
        script = Path(__file__).with_name("build-node.sh")
        cases = [["--bad", "1.0.0"], ["host;touch marker", "1.0.0"],
                 ["host", "$(touch marker)"], ["host", "1.0.0", "android"],
                 ["host", "1.0.0", "linux", "extra"]]
        for args in cases:
            result = subprocess.run(["/bin/bash", str(script), *args],
                                    capture_output=True, env={"PATH": "", "HOME": str(self.root)})
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn(b"usage:", result.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace-root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--metadata-json", type=Path, help="validate previously captured metadata locally")
    parser.add_argument("--format", choices=["json", "repos"], default="json")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(ClosureTests)
        return 0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1
    try:
        root = args.workspace_root.resolve(strict=True)
        manifest = root / "cyb/Cargo.toml"
        metadata = json.loads(args.metadata_json.read_text()) if args.metadata_json else read_metadata(manifest)
        result = closure(metadata, root, manifest)
        print("\n".join(result["repositories"]) if args.format == "repos" else json.dumps(result, indent=2))
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        print(f"build-siblings: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
