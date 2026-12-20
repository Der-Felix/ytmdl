#!/usr/bin/env python3
"""Measure how fast the app opens its lists and searches with a large library.

    python3 apple/Scripts/library-server.py        # in another terminal
    python3 apple/Scripts/measure.py --device "iPhone 17"
    python3 apple/Scripts/measure.py --mac

Builds the Debug app with optimisation, starts it with `--measure` against the
server on loopback and prints a table. A time runs from the tap to the rows
being on screen and includes the app's own waiting while typing. The app gets a
bundle identifier of its own, so an installed app and its settings stay alone.
Times of a simulator say nothing about a phone; compare them with each other.
"""
import argparse
import importlib.util
import json
import pathlib
import shutil
import subprocess
import sys
import threading

APPLE = pathlib.Path(__file__).resolve().parents[1]
IDENTIFIER = 'org.ytmdl.player.measure'


def account():
    spec = importlib.util.spec_from_file_location('library_server', APPLE / 'Scripts' / 'library-server.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.USERNAME, module.PASSWORD


def sign(bundle, *options):
    """Ad hoc, because the changed identifier broke the signature of the build."""
    subprocess.run(['codesign', '--force', '--sign', '-', *options, bundle], check=True, capture_output=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument('--device', help='name or identifier of a simulator')
    target.add_argument('--mac', action='store_true')
    parser.add_argument('--server', default='http://127.0.0.1:59591', help='the default answers 60 ms away, port 59590 at once')
    parser.add_argument('--derived-data', default='/tmp/ytmdl-measure')
    parser.add_argument('--timeout', type=int, default=900, help='seconds until a run that hangs is given up')
    options = parser.parse_args()

    scheme, product = ('YTMDL-macOS', 'Debug') if options.mac else ('YTMDL-iOS', 'Debug-iphonesimulator')
    destination = 'platform=macOS,arch=arm64' if options.mac else 'generic/platform=iOS Simulator'
    subprocess.run(['xcodebuild', '-project', APPLE / 'YTMDL.xcodeproj', '-scheme', scheme, '-configuration', 'Debug', '-quiet',
                    '-destination', destination, '-derivedDataPath', options.derived_data, 'SWIFT_OPTIMIZATION_LEVEL=-O',
                    'CODE_SIGN_IDENTITY=-', 'build'], check=True)
    built = pathlib.Path(options.derived_data) / 'Build/Products' / product / f'{scheme}.app'
    app = pathlib.Path(options.derived_data) / f'{scheme}-measure.app'
    shutil.rmtree(app, ignore_errors=True)
    # Without the widgets, whose identifier would have to follow.
    shutil.copytree(built, app, symlinks=True, ignore=shutil.ignore_patterns('PlugIns'))
    # The bundle identifier decides where settings and files go.
    plist = app / ('Contents/Info.plist' if options.mac else 'Info.plist')
    subprocess.run(['plutil', '-replace', 'CFBundleIdentifier', '-string', IDENTIFIER, plist], check=True)
    arguments = ['--fixture-server', options.server, '--fixture-login', *account(), '--measure']
    if options.mac:
        sign(app, '--entitlements', APPLE / 'Resources/Mac.entitlements')
        command = [app / 'Contents/MacOS' / scheme, *arguments]
    else:
        sign(app)
        subprocess.run(['xcrun', 'simctl', 'bootstatus', options.device, '-b'], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(['xcrun', 'simctl', 'uninstall', options.device, IDENTIFIER], capture_output=True)
        subprocess.run(['xcrun', 'simctl', 'install', options.device, app], check=True)
        command = ['xcrun', 'simctl', 'launch', '--console-pty', '--terminate-running-process', options.device, IDENTIFIER, *arguments]

    print('| Step | Median ms | Slowest ms | Memory MB |\n| :--- | ---: | ---: | ---: |')
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    late = threading.Event()
    timer = threading.Timer(options.timeout, lambda: (late.set(), process.terminate()))
    timer.start()
    try:
        for line in process.stdout:
            if line.startswith('copy: '):
                print(line.strip(), file=sys.stderr, flush=True)
            if not line.startswith('MEASURED '):
                continue
            step = json.loads(line.removeprefix('MEASURED '))
            if step['name'] == 'done':
                return
            if step['name'] == 'failed':
                sys.exit('the app could not sign in; is library-server.py running?')
            cell = lambda key: '' if step.get(key) is None else f'{step[key]:.0f}'
            # A step that did not show anything in time ends its repetitions.
            tried = 'median' in step
            name = step['name'] + (f' ({step["runs"]:.0f} run{"s" * (step["runs"] != 1)})' if tried and step['runs'] != 5 else '')
            print(f'| {name} | {cell("median") or ("never" if tried else "")} | {cell("slowest")} | {cell("memory")} |', flush=True)
        if late.is_set():
            sys.exit(f'the app did not finish within {options.timeout} seconds')
        sys.exit('the app ended before the measurements were complete')
    finally:
        timer.cancel()
        process.terminate()


if __name__ == '__main__':
    main()
