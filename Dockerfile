# AFDS NAS P1-D local foundation.
# Base images are pinned to the multi-architecture index digests resolved
# during the P1-D dependency review. Only afds-nas is shipped at runtime.
# Set a fixed export timestamp for reproducible local builds.
ARG SOURCE_DATE_EPOCH=1797552000
FROM rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97 AS builder
WORKDIR /src
ENV CARGO_TERM_COLOR=never
COPY . .
RUN cargo build --release --locked -p afds-nas --bins

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime
LABEL org.opencontainers.image.title="AFDS NAS local foundation" \
      org.opencontainers.image.description="AFDS mTLS relay and separate enrollment entrypoint" \
      org.opencontainers.image.version="1.1.3-dev" \
      org.opencontainers.image.licenses="LicenseRef-MITNC-1.0"
RUN groupadd --system --gid 65532 afds \
    && useradd --system --uid 65532 --gid 65532 --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin afds \
    && mkdir -p /var/log/afds /etc/afds \
    && chown 65532:65532 /var/log/afds \
    && chmod 0700 /var/log/afds
COPY --from=builder /src/target/release/afds-nas /usr/local/bin/afds-nas
COPY --from=builder /src/target/release/afds-enroll /usr/local/bin/afds-enroll
COPY --from=builder /src/LICENSE /usr/share/doc/afds/LICENSE
RUN chmod 0555 /usr/local/bin/afds-nas /usr/local/bin/afds-enroll
STOPSIGNAL SIGTERM
USER 65532:65532
VOLUME ["/var/log/afds"]
EXPOSE 49157
HEALTHCHECK --interval=10s --timeout=3s --start-period=2s --retries=3 CMD ["/usr/local/bin/afds-nas", "healthcheck", "--socket", "/tmp/afds/health.sock"]
ENTRYPOINT ["/usr/local/bin/afds-nas"]
CMD ["serve", "--config", "/etc/afds/config.json", "--runtime-dir", "/tmp/afds"]
