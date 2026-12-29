# Среда для сборки окна под Linux. Старая glibc: программа пойдёт и на более новых системах.
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends build-essential pkg-config libwebkit2gtk-4.1-dev libssl-dev && rm -rf /var/lib/apt/lists/*
