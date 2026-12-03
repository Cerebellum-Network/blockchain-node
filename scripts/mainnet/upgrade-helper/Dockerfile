# Upgrade helper for Cere Mainnet node operators (guide #1 and guide #2, simple versions).
# Build from scripts/mainnet:  docker build -f upgrade-helper/Dockerfile -t cere-upgrade-helper .
# Run from the directory you start the node from, with that directory mounted at the same path:
#   docker run --rm -it -v /var/run/docker.sock:/var/run/docker.sock -v "$PWD:$PWD" -w "$PWD" \
#     cere-upgrade-helper upgrade
FROM docker:27.3.1-cli

RUN apk add --no-cache bash curl coreutils procps

COPY upgrade-check.sh /usr/local/bin/upgrade-check.sh
COPY upgrade-helper/cere-upgrade-helper.sh /usr/local/bin/cere-upgrade-helper.sh

ENTRYPOINT ["/usr/local/bin/cere-upgrade-helper.sh"]
