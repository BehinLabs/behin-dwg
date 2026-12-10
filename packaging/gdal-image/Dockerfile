# The GDAL driver (gdal_DWGLIB.so) and the `behin-dwg` command, built for one
# Debian release and its GDAL, shipped as a FROM-scratch image that other
# Docker builds copy from:
#
#   COPY --from=ghcr.io/behinlabs/behin-dwg-gdal:0.2.1-trixie-gdal3.10 \
#        /plugin/gdal_DWGLIB.so /usr/lib/x86_64-linux-gnu/gdalplugins/
#   COPY --from=ghcr.io/behinlabs/behin-dwg-gdal:0.2.1-trixie-gdal3.10 \
#        /bin/behin-dwg /bin/register-driver.sh /usr/local/bin/
#   RUN register-driver.sh
#
# register-driver.sh puts DWGLIB after DXF in GDAL's drivers.ini (see the
# script). Without it the plugin is registered first and claims .dxf files.
#
# A plugin must run in the GDAL minor version (and the C++ runtime) it was
# built with, so it is compiled here against Debian's own libgdal-dev and
# tested in a plain Debian image with only gdal-bin before it is shipped.
#
#   docker build -f packaging/gdal-image/Dockerfile -t behin-dwg-gdal .
#
# linux/amd64 only.

ARG DEBIAN=trixie
ARG RUST_VERSION=1.96.1
# The test stage's base: any image of the same Debian release (for example the
# downstream application's own base image).
ARG TEST_IMAGE=debian:${DEBIAN}-slim

FROM rust:${RUST_VERSION}-slim-${DEBIAN} AS build
# The GDAL minor version Debian ships; the build fails if it differs, so an
# image is never labelled with the wrong GDAL.
ARG GDAL_SERIES=3.10
RUN apt-get update \
 && apt-get install -y --no-install-recommends g++ libgdal-dev \
 && rm -rf /var/lib/apt/lists/*
RUN v="$(gdal-config --version)"; case "$v" in \
      "${GDAL_SERIES}".*) echo "GDAL $v" ;; \
      *) echo "Debian ships GDAL $v, not ${GDAL_SERIES}.x: set GDAL_SERIES" >&2; exit 1 ;; \
    esac
WORKDIR /src
COPY . .
# The target directory is a cache mount (kept between local builds), so the
# results are copied out in the same step.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p dwg-gdal -p behin-dwg-cli \
 && gdal-plugin/build.sh --no-rust --out /out \
 && install -m 0755 target/release/behin-dwg /out/behin-dwg

# A runtime-like image: Debian's gdal-bin and nothing from the build. The
# driver goes into GDAL's default plugin directory, where downstream images
# put it too.
FROM ${TEST_IMAGE} AS test
RUN apt-get update \
 && apt-get install -y --no-install-recommends gdal-bin \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/gdal_DWGLIB.so /usr/lib/x86_64-linux-gnu/gdalplugins/
COPY --from=build /out/behin-dwg /usr/local/bin/
COPY packaging/gdal-image/register-driver.sh /usr/local/bin/
RUN register-driver.sh
COPY gdal-plugin/test.sh packaging/gdal-image/smoke.sh /smoke/
RUN /smoke/smoke.sh > /BUILD_CHECKED

FROM scratch AS artifact
ARG VERSION=dev
ARG REVISION=unknown
LABEL org.opencontainers.image.title="behin-dwg-gdal" \
      org.opencontainers.image.description="GDAL/OGR DWG driver (gdal_DWGLIB.so) and the behin-dwg CLI for Debian's GDAL" \
      org.opencontainers.image.source="https://github.com/BehinLabs/behin-dwg" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"
COPY --from=build /out/gdal_DWGLIB.so /out/GDAL_VERSION /plugin/
COPY --from=build /out/behin-dwg /bin/behin-dwg
COPY --chmod=0755 packaging/gdal-image/register-driver.sh /bin/register-driver.sh
COPY LICENSE THIRD_PARTY_NOTICES.md /share/
# Copying the test's output makes every build of this stage run the test.
COPY --from=test /BUILD_CHECKED /share/
