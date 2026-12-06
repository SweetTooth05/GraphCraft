# GraphCraft Studio is a single headless process. Build it without GPUI.
FROM rust:1.94-slim AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/core ./crates/core
COPY crates/lake ./crates/lake
COPY crates/streams ./crates/streams
COPY crates/pipelines ./crates/pipelines
COPY crates/agent ./crates/agent
COPY crates/auth ./crates/auth
COPY crates/plugins ./crates/plugins
COPY crates/jobs ./crates/jobs
COPY crates/studio ./crates/studio
# The workspace also declares app/mcp; keep their manifests present.
COPY crates/app/Cargo.toml ./crates/app/Cargo.toml
COPY crates/app/src ./crates/app/src
COPY crates/mcp ./crates/mcp
RUN cargo build --release -p graphcraft-studio

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libssl3 python3 python-is-python3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/graphcraft-studio /usr/local/bin/graphcraft-studio
RUN useradd --system --home /data --shell /usr/sbin/nologin graphcraft \
    && mkdir -p /data && chown -R graphcraft:graphcraft /data
USER graphcraft
VOLUME ["/data"]
EXPOSE 8790
ENTRYPOINT ["graphcraft-studio", "--root", "/data", "--host", "0.0.0.0", "--port", "8790"]
