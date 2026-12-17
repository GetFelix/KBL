# The dashboard (the Dioxus app's web build) built from this checkout and served by nginx, which
# also forwards /v1 to the tracker (the page calls the tracker at its own origin). nginx runs
# as a non-root user and listens on 8080. Build
# context: the repository root (dev/compose.yml does this).
# Base images are pinned by digest (node:24-bookworm, nginx-unprivileged:1-alpine); bump them
# on purpose. They come from Amazon's public mirror of the same images (the digests match
# Docker Hub's), because Docker Hub rate-limits shared CI runners. Only the final stage
# ships, so the build stage running as root is not in the image.
FROM public.ecr.aws/docker/library/node:24-bookworm@sha256:9d266751ca3d7fdbe651c878ffd5ad0a42fed49a18c283509267c97f025b7496 AS build
# rustup-init is fetched by version and checked against its published sha256 per platform,
# not piped from a script.
ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256_X86_64=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ARG RUSTUP_SHA256_AARCH64=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282
ARG RUST_TOOLCHAIN=1.100.0
RUN set -eu; \
    case "$(uname -m)" in \
      x86_64) arch=x86_64; sha="$RUSTUP_SHA256_X86_64" ;; \
      aarch64) arch=aarch64; sha="$RUSTUP_SHA256_AARCH64" ;; \
      *) echo "unsupported platform $(uname -m)" >&2; exit 1 ;; \
    esac; \
    curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${arch}-unknown-linux-gnu/rustup-init"; \
    echo "${sha}  /tmp/rustup-init" | sha256sum -c -; \
    chmod +x /tmp/rustup-init; \
    /tmp/rustup-init -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN" --target wasm32-unknown-unknown; \
    rm /tmp/rustup-init
ENV PATH=/root/.cargo/bin:$PATH
# The page is the Dioxus app (app/, docs/design/dioxus-port.md). dx builds with NO_DOWNLOADS, so
# every tool it runs comes from here: dx from the Dioxus release, wasm-bindgen-cli from crates.io
# at a locked version, wasm-opt from binaryen's release checked against its published sha256,
# and esbuild from this directory's package-lock. The Dioxus release publishes no checksums, so
# the dx tarballs are pinned to the sha256 of the files as first downloaded; building dx from
# crates.io instead takes about ten minutes, most of the quick start's budget. The tools are installed before the source is copied, so a
# change to the source rebuilds only the app. DX_TELEMETRY_ENABLED=0 keeps dx from reporting the
# build.
ARG DIOXUS_CLI_VERSION=0.7.12
ARG DIOXUS_CLI_SHA256_X86_64=3b69ca89fee16282f3486a87e5f0fa6e2eb3e44f4fc72f0ac38dae5b86a20dcb
ARG DIOXUS_CLI_SHA256_AARCH64=4e624bfa5aa01814b184d84c940fa9853f53fb09f858a16375b47de2c80c5037
ARG BINARYEN_VERSION=129
ARG BINARYEN_SHA256_X86_64=50b9fa62b9abea752da92ec57e0c555fee578760cd237c40107957715d2976ba
ARG BINARYEN_SHA256_AARCH64=81d46b86b10876ab615eec67e09fcc5615115a7b189cfe3d466725ee36c46ac2
RUN set -eu; \
    case "$(uname -m)" in \
      x86_64) arch=x86_64; sha="$BINARYEN_SHA256_X86_64" ;; \
      aarch64) arch=aarch64; sha="$BINARYEN_SHA256_AARCH64" ;; \
      *) echo "unsupported platform $(uname -m)" >&2; exit 1 ;; \
    esac; \
    curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/binaryen.tar.gz "https://github.com/WebAssembly/binaryen/releases/download/version_${BINARYEN_VERSION}/binaryen-version_${BINARYEN_VERSION}-${arch}-linux.tar.gz"; \
    echo "${sha}  /tmp/binaryen.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/binaryen.tar.gz -C /opt; \
    rm /tmp/binaryen.tar.gz
RUN set -eu; \
    case "$(uname -m)" in \
      x86_64) arch=x86_64; sha="$DIOXUS_CLI_SHA256_X86_64" ;; \
      aarch64) arch=aarch64; sha="$DIOXUS_CLI_SHA256_AARCH64" ;; \
      *) echo "unsupported platform $(uname -m)" >&2; exit 1 ;; \
    esac; \
    curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/dx.tar.gz "https://github.com/DioxusLabs/dioxus/releases/download/v${DIOXUS_CLI_VERSION}/dx-${arch}-unknown-linux-gnu.tar.gz"; \
    echo "${sha}  /tmp/dx.tar.gz" | sha256sum -c -; \
    tar --no-same-owner -xzf /tmp/dx.tar.gz -C /root/.cargo/bin dx; \
    rm /tmp/dx.tar.gz
# The CLI must match the wasm-bindgen crate in the app's Cargo.lock exactly.
COPY app/Cargo.lock /tmp/app-Cargo.lock
RUN cargo install wasm-bindgen-cli --locked --version "$(grep -A1 '^name = "wasm-bindgen"$' /tmp/app-Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')"
# esbuild's install script only checks its binary; the platform package already carries it.
COPY dashboard/package.json dashboard/package-lock.json dashboard/.npmrc /tools/
RUN cd /tools && npm ci --ignore-scripts
WORKDIR /src
COPY . .
WORKDIR /src/app
RUN PATH="/opt/binaryen-version_${BINARYEN_VERSION}/bin:/tools/node_modules/.bin:$PATH" NO_DOWNLOADS=1 DX_TELEMETRY_ENABLED=0 \
      dx build --release --platform web --cargo-args=--locked

FROM public.ecr.aws/nginx/nginx-unprivileged:1-alpine@sha256:b5047b9b76845eac124358373c6852377c52e4b05834a47647e955dd91cb8f1e
# The base image renders templates into conf.d at start, after it has read the
# container's resolvers into NGINX_LOCAL_RESOLVERS.
ENV NGINX_ENTRYPOINT_LOCAL_RESOLVERS=1
# Writes the page's Content-Security-Policy before nginx starts (KBL_GATEWAY_ORIGINS,
# KBL_SIGN_IN_FILE; see the script).
COPY --chmod=755 dashboard/kbl-csp.sh /docker-entrypoint.d/15-kbl-csp.sh
COPY dashboard/nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --from=build /src/app/target/dx/kbl-app/release/web/public /usr/share/nginx/html
USER 101
