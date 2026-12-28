#!/usr/bin/env python3
"""Verify the built Zellij WASM plugin exports the required entry points.

Usage: check_plugin_exports.py [WASM_PATH]

WASM_PATH defaults to the release build target path.
"""
import sys
from pathlib import Path

DEFAULT_WASM = "target/wasm32-wasip1/release/showy-quota-zellij.wasm"


def main(argv):
    wasm = Path(argv[1] if len(argv) > 1 else DEFAULT_WASM)
    data = wasm.read_bytes()
    if data[:8] != b"\0asm\x01\0\0\0":
        print("not a WebAssembly module", file=sys.stderr)
        sys.exit(1)

    def uleb(offset, end):
        value = 0
        for shift in range(0, 35, 7):
            if offset >= end:
                sys.exit("truncated WASM integer")
            byte = data[offset]
            offset += 1
            if shift == 28 and byte > 0x0F:
                sys.exit("invalid WASM u32")
            value |= (byte & 0x7F) << shift
            if byte < 0x80:
                return value, offset

    exports = set()
    offset = 8
    while offset < len(data):
        section_id = data[offset]
        offset += 1
        section_size, offset = uleb(offset, len(data))
        section_end = offset + section_size
        if section_end > len(data):
            sys.exit("truncated WASM section")
        if section_id == 7:
            count, offset = uleb(offset, section_end)
            for _ in range(count):
                name_len, offset = uleb(offset, section_end)
                if offset + name_len >= section_end:
                    sys.exit("truncated WASM export")
                name = data[offset:offset + name_len].decode()
                offset += name_len
                kind = data[offset]
                offset += 1
                _, offset = uleb(offset, section_end)
                if kind == 0:  # Only functions are callable entry points.
                    exports.add(name)
            if offset != section_end:
                sys.exit("unexpected bytes in WASM export section")
        offset = section_end

    required = {"_start", "load", "update", "render", "plugin_version"}
    missing = required - exports
    if missing:
        print(f"missing WASM exports: {sorted(missing)}", file=sys.stderr)
        sys.exit(1)
    print(f"check plugin exports: ok ({wasm})")


if __name__ == "__main__":
    main(sys.argv)
