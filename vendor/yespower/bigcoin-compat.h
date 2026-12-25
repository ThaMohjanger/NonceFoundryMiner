// Copyright (c) 2026 Masashi Takamoto
// Distributed under the MIT software license, see the accompanying
// file COPYING or http://www.opensource.org/licenses/mit-license.php.
//
// Compiler shims for the vendored yespower sources. yespower-opt.c selects its
// code paths from the architecture macros GCC and Clang predefine; MSVC
// predefines none of them, so without this header MSVC silently compiles the
// generic non-x86 path, which is both slow and -- more importantly -- a
// different code path than the one the other platforms run.
//
// The values computed are of course identical either way; this only picks the
// implementation. See README.md in this directory for the full patch list.

#ifndef BITCOIN_CRYPTO_YESPOWER_BIGCOIN_COMPAT_H
#define BITCOIN_CRYPTO_YESPOWER_BIGCOIN_COMPAT_H

#if defined(_MSC_VER)

// On x86-64 both SSE2 and the 64-bit register set are part of the ABI, so these
// are unconditionally true for the only MSVC target Varve is built for. The
// names are reserved identifiers, which is the price of not editing the
// architecture gates in upstream's file.
#if defined(_M_X64) && !defined(__x86_64__)
#define __x86_64__ 1
#endif
#if (defined(_M_X64) || (defined(_M_IX86_FP) && _M_IX86_FP >= 2)) && !defined(__SSE2__)
#define __SSE2__ 1
#endif

#endif // _MSC_VER

// Thread-local storage. Upstream writes GCC's __thread, which MSVC spells
// __declspec(thread). Only yespower_tls() uses it, and Varve does not call
// yespower_tls() -- pow.cpp owns its own thread-local region so that the 2 MiB
// allocation is released when a thread exits instead of leaking -- but the
// declaration still has to compile.
#if defined(_MSC_VER)
#define YESPOWER_THREAD_LOCAL __declspec(thread)
#else
#define YESPOWER_THREAD_LOCAL __thread
#endif

// C99 array-parameter qualifiers, used throughout sha256.c as
//   uint32_t state[static restrict 8]
// MSVC's C front end rejects both qualifiers inside the brackets (C2219,
// C2059). Neither one affects the value computed: `static N` promises the
// caller passes at least N elements and `restrict` promises the pointers do
// not alias, both for the optimiser's benefit and the reader's. So they are
// simply dropped on MSVC, and left exactly as upstream wrote them everywhere
// else -- including the deliberate interaction with upstream's own `restrict`
// fallback #defines a few lines below each use.
#if defined(_MSC_VER)
#define YESPOWER_ARRAY_QUALS
#else
#define YESPOWER_ARRAY_QUALS static restrict
#endif

#endif // BITCOIN_CRYPTO_YESPOWER_BIGCOIN_COMPAT_H
