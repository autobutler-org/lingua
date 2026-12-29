# Build the compiler, then ship only the static binary.
#   docker build -t lingua .
#   docker run --rm -v "$PWD":/src -w /src lingua check money.lf
FROM rust:1.101.0-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends musl-tools && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN make build && cp "target/$(uname -m)-unknown-linux-musl/release/lingua" /lingua

FROM scratch
COPY --from=build /lingua /lingua
COPY THIRD_PARTY_LICENSES /
ENTRYPOINT ["/lingua"]
