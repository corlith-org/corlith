# A plain image with a shell that is not the build sandbox: the command line's tests show it is
# refused. `cargo xtask` tags it `corlith-test-shell:latest` before the tests run.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
