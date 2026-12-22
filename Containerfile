FROM docker.io/library/rust:1.100.0-slim-trixie

# Build dependencies for the checksummed GNU sed 4.10 reference,
# plus tools the official suite and starter harness need.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ed python3 ca-certificates curl make xz-utils gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy

ARG GNU_VERSION=4.10
ARG GNU_SHA256=b8e72182b2ec96a3574e2998c47b7aaa64cc20ce000d8e9ac313cc07cecf28c7
ARG GNU_TARBALL=sed-4.10.tar.xz
RUN curl -fsSL -o /tmp/gnu.tarball "https://ftpmirror.gnu.org/gnu/sed/sed-4.10.tar.xz" \
    && echo "${GNU_SHA256}  /tmp/gnu.tarball" | sha256sum -c \
    && mkdir /tmp/gb && tar -xJf /tmp/gnu.tarball -C /tmp/gb \
    && cd /tmp/gb/sed-4.10 && ./configure --prefix=/usr/local >/dev/null && make -j"$(nproc)" >/dev/null && make install >/dev/null \
    && /usr/local/bin/sed --version | head -n 1 \
    && cd / && rm -rf /tmp/gb /tmp/gnu.tarball

WORKDIR /work
