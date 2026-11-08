# EE FPU DIV.S oracle (issue #78)

Rebuilds, from the user's own disc and installed game, the 3555 distinct (`mul.s` result, divisor) -> hardware
`div.s` result pairs described in #78. Nothing from the game is stored here; the scripts read
`Gran Turismo 4.iso` and `~/Library/Application Support/GT4/core.elf` and write their output to the current directory.

```bash
python3 scan.py     # finds the 592 replay/license/usl* files in GT4.VOL (raw deflate behind 0xFFF7EEC5, -size) -> found.pkl
python3 oracle.py   # replays the cipher at 0x579E00 over the 15 known plaintext bytes -> pairs.pkl, pairs.txt
python3 data.py     # basic statistics
clang++ -O2 -o srt srt.cpp && ./srt   # radix-2 SRT scan (best: ~93%)
```

Cipher (from the recompiled code): state `s` (float bits) starts at `(seed & 0xFFFFFF) | 0x3F000000`, `seed` is the
file header word at +12, ciphertext starts at +0x40 and is `len` bytes (header word at +4). Per byte `c`:
`plain = c ^ b0 ^ b1 ^ b2` (the three low bytes of `s`), `s' = div(mul(FT[c], s), SB[b0]<<16 | SB[b1]<<8 | SB[b2] | 0x3F000000)`
with `FT` the 256 floats at 0x655888 and `SB` the 256 bytes at 0x655C90. `mul` truncates; `div` is the unknown.
At each of the 15 known steps exactly one of T-1, T, T+1 reproduces the next plaintext byte, which is the oracle.
