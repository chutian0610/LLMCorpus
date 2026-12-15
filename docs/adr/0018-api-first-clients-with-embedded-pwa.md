# Serve an API-first embedded PWA and leave room for future clients

The system will gain mobile and desktop clients over time, so the Rust daemon must expose a versioned local HTTP API rather than hiding behavior behind server-rendered pages. The first frontend is a TypeScript Vite React PWA using TanStack Query, Cytoscape.js, and responsive layouts. Its production build is embedded in or served by the Rust daemon, but its source remains a separate frontend package.

Clients call `/api/v1`; the API is documented with an OpenAPI-compatible schema. The MVP supports only same-device loopback access for status, search, reading the graph, and proposal review. It does not provide LAN listening, offline writes, multi-device task synchronization, push notifications, or native app distribution. The daemon is not exposed directly to the local network or public internet; future remote access will require a dedicated authenticated mode or a user-managed secure tunnel.
