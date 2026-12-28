# A computer of ours (111, x1) as the runner that builds the Linux x86_64 packages of a release
# (release.yml, `x86: 111`).
# In a container: the packages need Ubuntu 22.04's glibc, and what runs in it sees nothing of the
# computer it is on (no folder of it, no docker socket). What it keeps is the volume rq-runner.
#   docker build -t rq-runner .github/runner
#   gh api -X POST repos/AndyWeiBoan/recursion/actions/runners/registration-token -q .token   # into TOKEN, once
#   docker run -d --name rq-runner --init --restart unless-stopped --cpu-shares 256 --memory 24g \
#     -v rq-runner:/home/runner -e TOKEN -e NAME=x1 rq-runner
# 111 has podman and no root: built with `podman build`, registered by a first run that ends there
# (start.sh without its last line, with TOKEN and NAME=111), then kept running by rq-runner.container.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl git jq pkg-config python3 sudo unzip wget zip \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev libasound2-dev patchelf file \
    libfontconfig1-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev \
    libgl1-mesa-dev clang cmake squashfs-tools xz-utils
RUN useradd -m -s /bin/bash runner && echo 'runner ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/runner
ADD --checksum=sha256:54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f \
    https://github.com/actions/runner/releases/download/v2.339.1/actions-runner-linux-x64-2.339.1.tar.gz /opt/runner.tgz
RUN chmod 644 /opt/runner.tgz && mkdir /tmp/r && tar xzf /opt/runner.tgz -C /tmp/r && /tmp/r/bin/installdependencies.sh && rm -rf /tmp/r
COPY start.sh /start.sh
USER runner
WORKDIR /home/runner
CMD ["bash", "/start.sh"]
