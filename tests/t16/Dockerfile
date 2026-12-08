# syntax=docker/dockerfile:1
FROM eclipse-temurin:21-jdk-noble AS java-contract
WORKDIR /backend
COPY --from=backend . .
# Mesmo fixture normativo; o executor verifica antes a igualdade com o blob Git do backend.
COPY docs/vetor-hmac.json ./docs/vetor-hmac.json
RUN --mount=type=cache,target=/root/.m2 \
    sh ./mvnw -B -q -pl application -am \
    -Dtest=EventHmacVectorTest,EventChainHmacTest,CanonicalJsonTest \
    -Dsurefire.failIfNoSpecifiedTests=false test

FROM rust:1-trixie AS rust-contract
WORKDIR /client
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
COPY docs/vetor-hmac.json ./docs/vetor-hmac.json
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/client/target \
    cargo test -p argos-common -p argos-rules --locked \
    && cargo build -p argos-common --example sign_event --release --locked \
    && cp target/release/examples/sign_event /usr/local/bin/sign-event

FROM python:3.13-slim
WORKDIR /tests
RUN pip install --no-cache-dir requests==2.34.2 boto3==1.44.19 cryptography==48.0.1 "psycopg[binary]==3.3.3"
COPY --from=rust-contract /usr/local/bin/sign-event /usr/local/bin/sign-event
COPY --from=java-contract /backend/application/target/surefire-reports ./java-results
COPY docs/vetor-hmac.json ./vetor-hmac.json
COPY tests/t16/runtime.py ./t16_runtime.py
ENTRYPOINT ["python", "-u", "/tests/t16_runtime.py"]
