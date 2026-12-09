FROM node:lts-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-alpine AS server
RUN apk add --no-cache musl-dev ca-certificates
WORKDIR /app
COPY Cargo.* ./
COPY migrations ./migrations
COPY src ./src
COPY --from=web /web/build ./web/build
RUN cargo build --release

# Static musl binary plus CA certificates (for an HTTPS office server), nothing else.
FROM scratch
COPY --from=server /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=server /app/target/release/drivn /drivn
ENV DRIVN_DATA_DIR=/data
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/drivn"]
