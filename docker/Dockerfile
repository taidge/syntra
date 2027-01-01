# Build all runtime assets with the project's supported toolchain.
FROM node:22-bookworm-slim@sha256:e9f565d32859f0cbfb52125eafe8be39390f24dac302dc3cdf566e8ba3ab21ee AS pdf-assets
WORKDIR /web-build
COPY crates/frontend/package.json crates/frontend/package-lock.json ./crates/frontend/
RUN npm ci --prefix crates/frontend --ignore-scripts --no-audit --no-fund
COPY crates/frontend/build-pdf-assets.mjs ./crates/frontend/
RUN node crates/frontend/build-pdf-assets.mjs /web-assets/assets

FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS builder
RUN apt-get update && apt-get install -y --no-install-recommends python3 cmake && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY . .
RUN rustup target add wasm32-unknown-unknown
RUN cargo build --locked --release -p syntra-server && cargo build --locked --release -p syntra-frontend -p syntra-pdf-core --lib --target wasm32-unknown-unknown
RUN version="$(python3 -c 'import tomllib; print(next(p["version"] for p in tomllib.load(open("Cargo.lock","rb"))["package"] if p["name"]=="wasm-bindgen"))')" && cargo install wasm-bindgen-cli --locked --version "$version"
RUN target="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')" && mkdir -p /app/distribution/static/assets && cp "$target/release/syntra-server" /app/distribution/ && wasm-bindgen "$target/wasm32-unknown-unknown/release/syntra_frontend.wasm" --target web --out-dir /app/distribution/static/assets --out-name syntra_frontend && wasm-bindgen "$target/wasm32-unknown-unknown/release/syntra_pdf_core.wasm" --target web --out-dir /app/distribution/static/assets
RUN cargo metadata --locked --format-version 1 --filter-platform wasm32-unknown-unknown \
    | python3 -c 'import json, shutil, sys; from pathlib import Path; sapid = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "sapid"); shutil.copyfile(Path(sapid["manifest_path"]).parent / "styles/sapid.css", "/app/distribution/static/assets/sapid.css")'

FROM pdf-assets AS web-assets
COPY --from=builder /app/distribution/static/ /web-assets/
COPY static/ ./static/
COPY crates/pdf-ui/text-layer.js crates/pdf-ui/text-layer.css ./crates/pdf-ui/
COPY crates/frontend/assets/ ./crates/frontend/assets/
COPY crates/frontend/build-web.mjs crates/frontend/web-manifest.mjs ./crates/frontend/
RUN node crates/frontend/build-web.mjs /web-assets/assets

FROM debian:bookworm-slim@sha256:734a72b3d6142a71993b4bc580ca01d8ca687f77a2c422d96a961d3376b179bc
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 chromium chromium-sandbox fonts-liberation && rm -rf /var/lib/apt/lists/* && useradd --uid 10001 --create-home syntra && mkdir /data && chown syntra:syntra /data
WORKDIR /app
COPY --from=builder /app/distribution/syntra-server /app/syntra-server
COPY --from=web-assets /web-assets/ /app/static/
RUN cd /app/static && sha256sum --strict --quiet --check SHA256SUMS \
    && test "$(find . -type f | wc -l)" -eq "$((1 + $(wc -l < SHA256SUMS)))"
COPY config/ /app/config/
ENV RUST_LOG=info SYNTRA_ENV=production
USER syntra
EXPOSE 8080
CMD ["/app/syntra-server"]
