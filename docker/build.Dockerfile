# Defined build environment: ./dmake <target> runs the Makefile in a
# container of this image. Every version is fixed here.

FROM debian:bookworm-slim

ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=22.24.0
ARG GRADLE_VERSION=8.11.1
ARG ANDROID_CMDLINE_TOOLS=11076708
ARG ANDROID_PLATFORM=35
ARG ANDROID_BUILD_TOOLS=35.0.0
ARG ANDROID_NDK=27.2.12479018
ARG CARGO_NDK_VERSION=4.1.2

ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8

# Compilers; libudev (USB HID) and libdbus (BlueZ) headers; aarch64 cross
# compiler for the Raspberry Pi; mingw for the Windows check; JDK for Android.
RUN dpkg --add-architecture arm64 && apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl git make xz-utils unzip \
        build-essential pkg-config clang \
        libudev-dev libdbus-1-dev \
        gcc-aarch64-linux-gnu libc6-dev-arm64-cross libudev-dev:arm64 libdbus-1-dev:arm64 \
        gcc-mingw-w64-x86-64 \
        openjdk-17-jdk-headless \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo-tools/bin:/opt/rustup-cargo/bin:$PATH \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    PKG_CONFIG_aarch64_unknown_linux_gnu=/usr/bin/aarch64-linux-gnu-pkg-config \
    PKG_CONFIG_ALLOW_CROSS=1
RUN curl -fsSL https://sh.rustup.rs | CARGO_HOME=/opt/rustup-cargo sh -s -- -y --no-modify-path \
        --profile minimal --default-toolchain ${RUST_VERSION} --component rustfmt,clippy \
    && rustup target add aarch64-unknown-linux-gnu wasm32-unknown-unknown x86_64-pc-windows-gnu \
        aarch64-linux-android armv7-linux-androideabi x86_64-linux-android \
    && CARGO_HOME=/tmp/cargo cargo install --locked --root /opt/cargo-tools cargo-ndk --version ${CARGO_NDK_VERSION} \
    && rm -rf /tmp/cargo && chmod -R a+rX /opt

RUN curl -fsSL https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz \
      | tar -xJ -C /opt && ln -s /opt/node-v${NODE_VERSION}-linux-x64 /opt/node
ENV PATH=/opt/node/bin:$PATH

ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_NDK_HOME=/opt/android-sdk/ndk/${ANDROID_NDK} \
    JAVA_HOME=/usr/lib/jvm/java-17-openjdk-amd64
RUN curl -fsSL -o /tmp/gradle.zip https://services.gradle.org/distributions/gradle-${GRADLE_VERSION}-bin.zip \
    && unzip -q /tmp/gradle.zip -d /opt && ln -s /opt/gradle-${GRADLE_VERSION}/bin/gradle /usr/local/bin/gradle \
    && rm /tmp/gradle.zip \
    && mkdir -p ${ANDROID_HOME}/cmdline-tools \
    && curl -fsSL -o /tmp/tools.zip https://dl.google.com/android/repository/commandlinetools-linux-${ANDROID_CMDLINE_TOOLS}_latest.zip \
    && unzip -q /tmp/tools.zip -d ${ANDROID_HOME}/cmdline-tools \
    && mv ${ANDROID_HOME}/cmdline-tools/cmdline-tools ${ANDROID_HOME}/cmdline-tools/latest \
    && rm /tmp/tools.zip \
    && yes | ${ANDROID_HOME}/cmdline-tools/latest/bin/sdkmanager --licenses >/dev/null \
    && ${ANDROID_HOME}/cmdline-tools/latest/bin/sdkmanager --install \
        "platforms;android-${ANDROID_PLATFORM}" "build-tools;${ANDROID_BUILD_TOOLS}" \
        "platform-tools" "ndk;${ANDROID_NDK}" >/dev/null \
    && chmod -R a+rX ${ANDROID_HOME}

ENV CARGO_HOME=/cache/cargo \
    npm_config_cache=/cache/npm \
    GRADLE_USER_HOME=/cache/gradle \
    HOME=/cache/home \
    CARGO_TARGET_DIR=target/docker

CMD ["make"]
