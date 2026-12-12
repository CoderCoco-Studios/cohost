# @spec DEPLOY-ENG-003, DEPLOY-ENG-006, DEPLOY-ENG-022, DEPLOY-ENG-023, DEPLOY-ENG-024, DEPLOY-ENG-026, DEPLOY-ENG-030, DEPLOY-ENG-031, DEPLOY-ENG-033, DEPLOY-ENG-037
# moshi-server serving Kyutai STT, in two stages. The build stage installs the crate from crates.io at exactly 0.6.4 with
# the lockfile the crate ships, with CUDA support, on the CUDA 12.8 development image. The final stage starts from the CUDA 12.8
# base image of the same version and Ubuntu release and holds the server binary, the libraries it links that the base image
# lacks and the server configuration, stt.toml beside this file; no compiler, Rust toolchain, cargo directory or build tree.
# Build the image on a host with the NVIDIA Container Toolkit and BuildKit; compiling moshi-server takes several minutes the first time.

FROM nvidia/cuda:12.8.2-devel-ubuntu24.04 AS build

# cmake builds the Opus and SentencePiece sources that moshi-server's crates compile in.
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl build-essential cmake pkg-config libssl-dev python3 python3-dev \
    && rm -rf /var/lib/apt/lists/*

# Rust 1.100.0, the stable channel's version on 2026-11-23, minimal profile
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:${PATH}
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain 1.100.0

# bindgen_cuda (a build dependency of the CUDA kernels) reads the GPU compute capability from this variable instead of running
# nvidia-smi, which is absent at image build time. 120 is the RTX 50-series (Blackwell) capability. The cargo registry and the
# compile's target directory are BuildKit cache mounts, so a rebuild reuses unchanged crates and none of those files lands in a
# layer. bindgen_cuda keeps a kernel it compiled earlier, whatever the capability or the CUDA version, so each CUDA version
# (CUDA_VERSION, set by the base image) and capability has a target directory of its own.
ARG CUDA_COMPUTE_CAP=120
ENV CUDA_COMPUTE_CAP=${CUDA_COMPUTE_CAP}
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/tmp/moshi-target,sharing=locked \
    cargo install --locked --version =0.6.4 --features cuda --target-dir /tmp/moshi-target/cuda${CUDA_VERSION}-sm${CUDA_COMPUTE_CAP} moshi-server --root /usr/local

# The base image of the build stage with devel replaced by base. moshi-server links libpython3.12, libcublas and libcurand, which
# the base image does not hold; the 12.8 in a CUDA library package's name selects the 12.8 build. The NVIDIA Container Toolkit
# mounts libcuda.so.1 from the host driver when the container starts.
FROM nvidia/cuda:12.8.2-base-ubuntu24.04

ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends libpython3.12t64 libcublas-12-8 libcurand-12-8 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /usr/local/bin/moshi-server /usr/local/bin/moshi-server
COPY stt.toml /etc/moshi/stt.toml
EXPOSE 8080
