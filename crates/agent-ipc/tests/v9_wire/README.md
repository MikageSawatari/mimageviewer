# Frozen adapter IPC 9 fixture

Source: `424094a61`, before section 1.957 media metadata. Do not regenerate from current types.
The shipped types, handshake, MCP projection, schemas and embedded tool JSON are frozen
using the v8 fixture model introduced in `8f4022165`. Only test modules were removed,
module imports/helper visibility adjusted, and the help query cap frozen at 200.
The schema checker is reused unchanged from v8. `hello.frame` is fixed length-prefixed
UTF-8 JSON for fixture/1, request id 1.
