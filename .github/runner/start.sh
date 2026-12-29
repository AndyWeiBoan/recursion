# Registered on its first start, with TOKEN; it updates itself from then on, in its volume.
set -e
mkdir -p ~/actions && cd ~/actions
[ -x run.sh ] || tar xzf /opt/runner.tgz
[ -f .runner ] || ./config.sh --unattended --replace --url https://github.com/AndyWeiBoan/recursion --name "${NAME:-x1}" --labels "recursion-release,${NAME:-x1}" --token "$TOKEN"
unset TOKEN
exec ./run.sh
