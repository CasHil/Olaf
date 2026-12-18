# syntax=docker/dockerfile:1
# The Rust port in the container upstream ships (targets/docker/Dockerfile):
# one static musl binary in an image with no shell, running as user 65532,
# with the index under /data and the music mounted at /music. Build from
# the repository root:
#   docker build -f rust/docker/Dockerfile -t olaf-rs .
# Each architecture builds natively (use QEMU or a native runner for arm64).
FROM rust:1.97.0-alpine3.24 AS builder
WORKDIR /src
# The C core and LMDB, upstream's vendored FFmpeg and its decoder glue, and
# the web pages the REST server includes.
COPY src/ src/
COPY targets/cli/ targets/cli/
COPY rust/olaf/ rust/olaf/
COPY rust/cli/ rust/cli/
# Upstream builds for the baseline CPU; so does the musl target by default.
# RUSTUP_TOOLCHAIN skips the clippy and rustfmt the toolchain file asks for.
ENV RUSTUP_TOOLCHAIN=1.97.0
# FFmpeg is compiled by Zig's clang, as upstream does (rust/cli/build.rs).
RUN apk add --no-cache python3 py3-pip && \
    pip install --no-cache-dir --break-system-packages ziglang==0.17.1
ENV OLAF_ZIG="python3 -m ziglang"
RUN cd rust/cli && cargo build --release --locked && \
    strip target/release/olaf && \
    ! ldd target/release/olaf 2>/dev/null | grep -q '=>'

# The same layout as upstream's, CA bundle included (this port has no TLS
# client, but scripts in the image may rely on SSL_CERT_FILE).
RUN mkdir -p /rootfs/usr/local/bin /rootfs/etc/ssl /rootfs/tmp /rootfs/data/db /rootfs/data/cache /rootfs/music && \
    cp /etc/ssl/cert.pem /rootfs/etc/ssl/cert.pem && \
    chmod 1777 /rootfs/tmp && chown -R 65532:65532 /rootfs/data

# Distroless: no shell, package manager, or build tools.
FROM scratch
ARG VERSION=dev
ARG REVISION=unknown
ARG CREATED
LABEL org.opencontainers.image.title="olaf-rs" \
      org.opencontainers.image.description="Lightweight acoustic fingerprinting (Rust port of Olaf) with FFmpeg" \
      org.opencontainers.image.source="https://github.com/CasHil/olaf-rs" \
      org.opencontainers.image.url="https://github.com/CasHil/olaf-rs" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later" \
      org.opencontainers.image.version=$VERSION \
      org.opencontainers.image.revision=$REVISION \
      org.opencontainers.image.created=$CREATED
COPY --from=builder /rootfs/ /
COPY --from=builder /src/rust/cli/target/release/olaf /usr/local/bin/olaf
COPY targets/cli/vendored/ffmpeg/upstream/COPYING.LGPLv2.1 targets/cli/vendored/ffmpeg/README.md /usr/share/licenses/olaf/ffmpeg/
COPY LICENSE /usr/share/licenses/olaf/LICENSE
COPY src/vendored/gbr/LICENSE src/vendored/gbr/NOTICE /usr/share/licenses/olaf/gbr/
COPY src/vendored/lmdb/LMDB-LICENSE src/vendored/lmdb/LMDB-COPYRIGHT /usr/share/licenses/olaf/
COPY targets/docker/olaf_config.json /usr/local/bin/olaf_config.json
ENV HOME=/data PATH=/usr/local/bin SSL_CERT_FILE=/etc/ssl/cert.pem
USER 65532:65532
WORKDIR /music
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/olaf"]
CMD ["help"]
