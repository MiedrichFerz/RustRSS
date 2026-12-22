# Homeserver-Image: baut nur das Kommandozeilenprogramm `reader` (ohne GUI).

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p reader

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 1000 --create-home reader \
 && mkdir /data && chown reader:reader /data
COPY --from=build /src/target/release/reader /usr/local/bin/reader

USER reader
# Config und Datenbank liegen im Volume /data.
ENV READER_CONFIG=/data/config.toml
VOLUME /data
EXPOSE 7070
CMD ["reader", "serve", "--listen", "0.0.0.0:7070", "--every", "30"]
