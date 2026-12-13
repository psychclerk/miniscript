#!/usr/bin/env python3
"""Probe every DLL/function imported by a PE on this machine (Windows).

For each imported DLL it tries to load it, reports the actual path of the
DLL that was resolved (exposing shadowed/rogue DLLs on PATH), and then
GetProcAddress's every imported function, flagging any missing entry point.
This pinpoints the exact DLL + function behind STATUS_ENTRYPOINT_NOT_FOUND
(0xC0000139), which kills the process before main() ever runs.

Usage:
    python tools\\check_imports.py [path\\to\\msrun.exe]
"""
import ctypes
import os
import sys

if os.name == "nt":
    from ctypes import wintypes

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe_imports import parse_imports


def main():
    if sys.platform != "win32":
        print("this tool must run on Windows")
        return 2
    if len(sys.argv) < 2:
        exe = os.path.join("target", "release", "msrun.exe")
    else:
        exe = sys.argv[1]
    if not os.path.exists(exe):
        print("file not found: %s" % exe)
        return 2

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    get_module_file_name = k32.GetModuleFileNameW
    get_module_file_name.argtypes = [wintypes.HMODULE, wintypes.LPWSTR, wintypes.DWORD]
    get_module_file_name.restype = wintypes.DWORD
    get_proc_address = ctypes.WINFUNCTYPE(
        ctypes.c_void_p, wintypes.HMODULE, ctypes.c_void_p
    )(("GetProcAddress", k32))

    imports = parse_imports(exe)
    print("probing %d DLLs imported by %s\n" % (len(imports), exe))
    bad = 0
    loaded = []
    for dll, funcs in imports:
        try:
            mod = ctypes.WinDLL(dll)
        except OSError as e:
            print("LOAD FAIL  %-42s %s" % (dll, e))
            bad += 1
            continue
        loaded.append(mod)
        h = mod._handle
        buf = ctypes.create_unicode_buffer(1024)
        get_module_file_name(h, buf, 1024)
        missing = []
        for f in funcs:
            if f.startswith("(ordinal "):
                ordv = int(f.split()[1].rstrip(")"))
                ptr = get_proc_address(h, ctypes.c_void_p(ordv))
            else:
                name = ctypes.create_string_buffer(f.encode("mbcs"))
                ptr = get_proc_address(h, ctypes.cast(name, ctypes.c_void_p))
            if not ptr:
                missing.append((f, ctypes.GetLastError()))
        if missing:
            print("MISSING    %-42s [%s]" % (dll, buf.value))
            for f, err in missing:
                print("               -> %s (GetLastError=%d)" % (f, err))
            bad += len(missing)
        else:
            print("OK         %-42s [%s] (%d funcs)" % (dll, buf.value, len(funcs)))

    print()
    if bad:
        print("PROBLEM FOUND: %d unresolved DLL/entry point(s) — that is the cause of 0xC0000139" % bad)
    else:
        print("ALL IMPORTS RESOLVE on this machine (%d DLLs, 0 problems)" % len(loaded))
        print("=> the failure is likely a manifest/search-path issue at process start;")
        print("   check for rogue DLLs in the exe directory and on PATH:")
        exe_dir = os.path.dirname(os.path.abspath(exe))
        for f in sorted(os.listdir(exe_dir)):
            if f.lower().endswith(".dll"):
                print("   %s\\%s" % (exe_dir, f))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
