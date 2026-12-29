# Build the compiler, then ship only the static binary.
#   docker build -t lingua .
#   docker run --rm -v "$PWD":/src -w /src lingua check money.lf
FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY . .
RUN make build && cp "target/$(uname -m)-unknown-linux-musl/release/lingua" /lingua

FROM scratch
COPY --from=build /lingua /lingua
ENTRYPOINT ["/lingua"]
