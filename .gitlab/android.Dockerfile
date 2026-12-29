# Image de compilation Android de la CI GitLab : celle de Linux, Java et les
# cibles Rust. Le SDK d'Android, sous licence de Google, n'y est pas : il est
# installé sur la machine du runner et monté dans /android.
#   podman build -t synkeus-android -f .gitlab/android.Dockerfile .
FROM localhost/synkeus-linux:latest
ENV ANDROID_HOME=/android NDK_HOME=/android/ndk/28.2.13676358 \
    JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64
RUN apt-get update \
    && apt-get install -y --no-install-recommends openjdk-21-jdk-headless unzip \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
