# minisign only, to put a password on the updater signing key
# (scripts/protect-signing-key.sh runs it without network).
FROM alpine:3.22@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f
RUN apk add --no-cache minisign
