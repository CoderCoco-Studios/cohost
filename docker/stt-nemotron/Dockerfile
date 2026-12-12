# @spec DEPLOY-ENG-002, DEPLOY-ENG-005, DEPLOY-ENG-021, DEPLOY-ENG-022, DEPLOY-ENG-025, DEPLOY-ENG-027, DEPLOY-ENG-032, DEPLOY-ENG-033, DEPLOY-ENG-036, DEPLOY-ENG-037
# NeMo-Speech.cpp serving Nemotron Speech Streaming, in two stages. The build stage fetches the source at the commit of
# tag v0.3.0 and builds it with the project's cuda-server preset (docs/build.md) on the CUDA 12.8 development image. The final
# stage starts from the CUDA 12.8 base image of the same version and Ubuntu release and holds the install prefix, the libraries
# the server links that the base image lacks (SentencePiece, OpenMP, cuBLAS, NCCL) and the system curl, which the server runs for
# model downloads and the healthcheck runs for /ready; no compiler, source tree or build tree.
# Build the image on a host with the NVIDIA Container Toolkit and BuildKit; the first build takes several minutes.

FROM nvidia/cuda:12.8.2-devel-ubuntu24.04 AS build

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git cmake ninja-build pkg-config build-essential python3 \
       libsentencepiece-dev libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# NeMo-Speech.cpp v0.3.0, pinned to the commit the tag names
RUN git clone https://github.com/NVIDIA/NeMo-Speech.cpp.git /src && git -C /src checkout 20999cc921d2b14aa58708f61756a8b2e787ba20

WORKDIR /src
RUN git submodule update --init --recursive

# GPU architectures for the CUDA kernels: 120 is the Blackwell (RTX 50-series) target. There is no GPU at image build time, so
# GGML_NATIVE is OFF, as the upstream Dockerfile sets it. The build directory is a BuildKit cache mount, locked against a
# second build writing it at once: none of the build tree lands in a layer. The layer that clones the source comes back from the
# layer cache with the file times of the build that made it, so ninja would take objects built from another commit as current;
# the directory therefore holds a stamp of the source commit, the CUDA version and the architecture, and is emptied when the
# stamp differs. A build of the same commit, CUDA version and architecture reuses the objects that did not change.
ARG CUDA_ARCH=120
RUN --mount=type=cache,target=/src/build/cuda-server,sharing=locked \
    stamp="$(git -C /src rev-parse HEAD) ${CUDA_VERSION} ${CUDA_ARCH}" \
    && { [ "$(cat build/cuda-server/.stamp 2>/dev/null)" = "$stamp" ] || find build/cuda-server -mindepth 1 -delete; } \
    && echo "$stamp" > build/cuda-server/.stamp \
    && scripts/configure.sh cuda-server -DGGML_NATIVE=OFF -DCMAKE_CUDA_ARCHITECTURES=${CUDA_ARCH} \
    && cmake --build --preset cuda-server \
    && cmake --install build/cuda-server --prefix /opt/nemo-speech

# The base image of the build stage with devel replaced by base, which holds libcudart. libcublas is the package NVIDIA's
# runtime image installs, and its 12.8 name selects the 12.8 build. libnccl2 carries no CUDA version in its name, and an unpinned
# install resolves to the newest CUDA line, so it is pinned to the 12.8 build NVIDIA's runtime image of CUDA 12.8.2 holds. The
# NVIDIA Container Toolkit mounts libcuda.so.1 from the host driver when the container starts. The server and its libraries find
# each other through the RUNPATH the build gives them, so no LD_LIBRARY_PATH is set.
FROM nvidia/cuda:12.8.2-base-ubuntu24.04

ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends curl libsentencepiece0 libgomp1 libcublas-12-8 libnccl2=2.26.2-1+cuda12.8 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /opt/nemo-speech /opt/nemo-speech
ENV PATH=/opt/nemo-speech/bin:${PATH}
EXPOSE 8080
