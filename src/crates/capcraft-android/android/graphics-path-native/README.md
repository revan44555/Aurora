# AndroidX Graphics Path native compatibility build

This directory contains the upstream AndroidX Graphics Path native sources, mirrored from
[androidx/androidx](https://github.com/androidx/androidx) at commit
`f40868662ced629bbdf35a988e5a9d3a9606b76f` (2026-12-05).

The source files retain their Apache-2.0 license headers. Aurora rebuilds only
`libandroidx.graphics.path.so` with the Android NDK and packages that binary into the
upstream `androidx.graphics:graphics-path:1.1.0` AAR. The AAR's Java/Kotlin classes,
manifest, and metadata remain unchanged.

The only compatibility-specific linker change is the addition of
`-Wl,-z,common-page-size=16384` alongside the upstream 16 KB maximum page-size flag.
This ensures the GNU_RELRO end is padded to a 16 KB boundary with older and newer LLD
toolchains alike.
