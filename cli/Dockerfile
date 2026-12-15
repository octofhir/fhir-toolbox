# syntax=docker/dockerfile:1
# Build with cli/Dockerfile and the directory of verified release assets as context.
FROM debian:bookworm-slim AS unpack
ARG TARGETARCH
WORKDIR /build
COPY SHA256SUMS octofhir-*-unknown-linux-gnu.tar.gz ./
RUN set -eu; case "$TARGETARCH" in amd64) cpu=x86_64 ;; arm64) cpu=aarch64 ;; *) exit 1 ;; esac; \
    archive="octofhir-$cpu-unknown-linux-gnu.tar.gz"; \
    grep -F "  $archive" SHA256SUMS | sha256sum -c -; \
    tar -xzf "$archive" octofhir LICENSE NOTICE

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libsqlite3-0 \
    && rm -rf /var/lib/apt/lists/* && mkdir -p /home/octofhir /work && chown 10001:10001 /home/octofhir /work
COPY --from=unpack /build/octofhir /usr/local/bin/
COPY --from=unpack /build/LICENSE /build/NOTICE /usr/share/doc/octofhir/
ENV HOME=/home/octofhir
USER 10001:10001
WORKDIR /work
ENTRYPOINT ["octofhir"]
CMD ["--help"]
