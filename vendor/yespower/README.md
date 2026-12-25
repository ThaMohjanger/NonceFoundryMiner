# yespower (vendored)

Yespower 1.0 proof of work used by NonceFoundry Miner for VARV, BI3 and custom Yespower parameters. `nfm.c` is a small wrapper that keeps one scratch region per mining thread.

## Provenance

| | |
|---|---|
| Upstream | <https://www.openwall.com/yespower/> |
| Version | yespower 1.0.1 (2019-06-30) |
| Tarball | `yespower-1.0.1.tar.gz` |
| Tarball sha256 | `0e1eb612e3fa23a0b19aa5bbe944000b501b17d8bbb38cfa383a1f4376ead029` |
| Author | Alexander Peslyak (Solar Designer); SHA-256 and PBKDF2 by Colin Percival |
| Licence | BSD-2-Clause for `sha256.*`/`sysendian.h`/`yespower.h`; the `yespower-*.c` files are released under even weaker terms ("redistribution and use ... are permitted") |

Both licences are compatible with the Apache-2.0 licence this project ships under.

## Parameters Varve uses

    version      YESPOWER_1_0
    N            2048
    r            8              -> 2 MiB of RAM per hash
    pers         "BigCoin/yespower1.0"

These are fixed in `src/pow.cpp` and are consensus. Do not change them: a
different `pers` string, or different `N`/`r`, is a different hash function and
therefore a different chain.

The input is the 80-byte block header, serialised exactly as for the
double-SHA256 hash. The 32-byte output is compared against the target the same
way. `CBlockHeader::GetHash()` remains double-SHA256 and keeps its role as the
block's identity (block index keys, `hashPrevBlock`, inv messages, the
explorer); only the value compared against the target changes.

## Local modifications

`sha256.h`, `sysendian.h`, `insecure_memzero.h`, `yespower.h` and
`yespower-platform.c` are byte-for-byte upstream. Only `yespower-opt.c` and
`sha256.c` are patched, in five places. Four are portability and one is an
upstream bug; none of them touches the computed value.

1. `yespower-opt.c`: `#include "bigcoin-compat.h"` added at the top of the
   first preprocessing pass, before the architecture gates read `__SSE2__` /
   `__x86_64__`.
2. `yespower-opt.c`: the six informational `#warning` directives are commented
   out. MSVC has no `#warning`, and the text of each is preserved in the
   comment that replaces it.
3. `yespower-opt.c`: `static __thread` becomes `static YESPOWER_THREAD_LOCAL`
   in `yespower_tls()`, which `bigcoin-compat.h` maps to `__thread` or
   `__declspec(thread)`. Varve does not call `yespower_tls()`; `pow.cpp`
   keeps its own thread-local region so that the 2 MiB allocation is freed when
   a thread exits rather than leaked for the lifetime of the process.
4. `yespower-opt.c`: on the `__x86_64__ && !__GNUC__` path -- which is to say,
   on MSVC and nowhere else -- upstream writes

       static volatile uint64_t Smask2var = Smask2;
       #define DECL_SMASK2REG uint64_t Smask2reg = Smask2var;

   and that does not compile. `Smask2` is only `#define`d at the *end* of the
   first preprocessing pass and then redefined for the second, so at this point
   in pass 1 it is not a macro at all; and a single file-scope variable could
   not serve both passes' different masks anyway. The two lines are replaced by

       #define DECL_SMASK2REG uint64_t Smask2reg = Smask2;

   i.e. by exactly what the `__GNUC__` branch immediately above already does,
   so that `Smask2` expands at the use site to the right constant for each
   pass. The `volatile` variable was only ever an instruction-selection hint.
   GCC and Clang take the branch above this one and are unaffected.
5. `sha256.c`: the C99 array parameters `[static restrict N]` become
   `[YESPOWER_ARRAY_QUALS N]` (15 occurrences), and `bigcoin-compat.h` is
   included to supply that macro. MSVC's C front end rejects both qualifiers
   inside the brackets (C2219, C2059); the macro expands to `static restrict`
   on every other compiler, so their preprocessed output is unchanged. Both
   qualifiers are promises to the optimiser and the reader -- that the caller
   passes at least N elements, and that the pointers do not alias -- and
   neither affects the value computed.

`bigcoin-compat.h` is the only file here that is not upstream's.

`insecure_memzero()` is upstream's no-op. That is correct here and not an
oversight: every byte hashed is a public block header, so there is nothing to
wipe.

The patches were produced and verified by an asserted script, so re-deriving
this directory from the upstream tarball reproduces it exactly. `diff -ru`
against the tarball should show the hunks above and nothing else.

## Verification

Upstream ships known-answer vectors in `TESTS-OK`, together with an
independent reference implementation (`yespower-ref.c`) that was deliberately
written to be slow and obvious. Both the optimised and the reference
implementation were run against those vectors, before and after vendoring, and
agree:

    XOR of yespower(10, ...) = 8d 13 c5 fb 07 30 96 75 d1 b8 48 92 77 ba 4b e4
                               40 33 be df ae 7a 60 43 8a 9b e2 1f 3a 7b 12 37

`src/test/pow_tests.cpp` additionally pins the hash of a fixed 80-byte header
at Varve's parameters, so an accidental change to the parameters, the
serialisation, or the vendored code fails the test suite rather than forking
the chain. That vector is reproducible from this description alone, without
needing a Varve block -- the input is simply the 80 bytes `0x00`..`0x4f`:

    pers      "BigCoin/yespower1.0" (19 bytes, no terminator)
    raw       757a410daff6f040692bdb64ff06bf6f00b95de24b9616f66e70ef6c7087e1e3
    uint256   e3e187706cef706ef616964be25db9006fbf06ff64db2b6940f0f6af0d417a75

(the second line is the same 32 bytes in the byte order a C++ `uint256{"..."}`
literal takes.) The optimised and the reference implementation produce it
identically, and it is unchanged by all five patches above.

## Cost

About 1 ms and 2 MiB per hash on a current x86-64 core, which is roughly a
million times more expensive than double-SHA256. That is the entire point --
it is what makes the existing SHA-256 mining hardware useless here -- but it
also means the node is spending real CPU to validate headers. The consequences
are documented at the call sites in `src/pow.cpp` and `src/validation.cpp`.
