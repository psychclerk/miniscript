#!/usr/bin/env python3
"""Dump the DLL import table of a Windows PE (.exe/.dll) without dependencies.

Usage:
    python pe_imports.py C:\\ahk\\ms\\rust\\target\\release\\msrun.exe

Prints every DLL the executable links against together with the imported
function names.  Windows aborts a process with status 0xC0000139
(STATUS_ENTRYPOINT_NOT_FOUND) when any listed function is missing from the
DLL available on the machine, before the program's main() runs -- this tool
identifies which DLL/function pair is the likely culprit.
"""
import struct
import sys


def rva_to_offset(rva, sections):
    for name, vsize, vaddr, rawsize, rawptr in sections:
        if vaddr <= rva < vaddr + max(vsize, rawsize):
            return rawptr + (rva - vaddr)
    return None


def read_cstr(data, off):
    end = data.find(b"\x00", off)
    return data[off:end if end != -1 else len(data)].decode("latin-1")


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    with open(sys.argv[1], "rb") as fh:
        data = fh.read()
    if data[:2] != b"MZ":
        print("not a PE file (no MZ header)")
        return 1
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_off:pe_off + 4] != b"PE\x00\x00":
        print("not a PE file (no PE signature)")
        return 1
    coff = pe_off + 4
    machine, nsec, _, _, _, opt_size, _ = struct.unpack_from("<HHIIIHH", data, coff)
    opt = coff + 20
    magic = struct.unpack_from("<H", data, opt)[0]
    if magic == 0x20B:      # PE32+
        dd_off = opt + 112
        thunk_size = 8
    elif magic == 0x10B:    # PE32
        dd_off = opt + 96
        thunk_size = 4
    else:
        print("unknown optional header magic 0x%X" % magic)
        return 1
    import_rva, import_size = struct.unpack_from("<II", data, dd_off + 8 * 1)

    sec_off = opt + opt_size
    sections = []
    for i in range(nsec):
        base = sec_off + 40 * i
        name = data[base:base + 8].rstrip(b"\x00").decode("latin-1")
        vsize, vaddr, rawsize, rawptr = struct.unpack_from("<IIII", data, base + 8)
        sections.append((name, vsize, vaddr, rawsize, rawptr))

    off = rva_to_offset(import_rva, sections)
    if off is None:
        print("no import table")
        return 1
    print("machine=0x%04X  imports at RVA 0x%X:" % (machine, import_rva))
    total = 0
    while True:
        oft, tds, fc, name_rva, ft = struct.unpack_from("<IIIII", data, off)
        if name_rva == 0:
            break
        dll = read_cstr(data, rva_to_offset(name_rva, sections))
        print("\n%s" % dll)
        thunk_rva = oft or ft
        t_off = rva_to_offset(thunk_rva, sections)
        while True:
            if thunk_size == 8:
                val = struct.unpack_from("<Q", data, t_off)[0]
            else:
                val = struct.unpack_from("<I", data, t_off)[0]
            if val == 0:
                break
            if val & (1 << (thunk_size * 8 - 1)):
                ordinal = val & 0xFFFF
                print("    (ordinal %d)" % ordinal)
            else:
                fname = read_cstr(data, rva_to_offset(val, sections) + 2)
                print("    %s" % fname)
            total += 1
            t_off += thunk_size
        off += 20
    print("\n%d imported functions total" % total)
    return 0


if __name__ == "__main__":
    sys.exit(main())
