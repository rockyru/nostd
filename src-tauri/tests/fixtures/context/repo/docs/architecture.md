# Architecture

Synthetic evaluation fixture.

The web client (`src/`) talks to the server (`server/`) over a JSON HTTP API.
Requests are throttled per user on the server. The client keeps a session in
local storage and renews it before expiry.

## Components

- Web client: TypeScript, theme switching, API client.
- Server: Rust, configuration from the environment, SQL schema migrations.
