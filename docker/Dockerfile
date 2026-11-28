# The Rust toolchain for Lokalschrift. Builds Windows binaries from Linux, using MinGW so that no
# Microsoft SDK is needed. Native libraries are only used through their C APIs, loaded at runtime.
FROM rust:1-slim-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix mingw-w64-tools \
        make perl ca-certificates pkg-config \
    && rm -rf /var/lib/apt/lists/*

RUN rustup target add x86_64-pc-windows-gnu \
    && rustup component add clippy rustfmt \
    && cargo install cargo-about --locked --version 0.8.4 \
    && rm -rf /usr/local/cargo/registry

ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix \
    CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix \
    AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar

WORKDIR /work
