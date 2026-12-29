# Builds the program and the installer for Windows on Linux.
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix nsis ca-certificates gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*
