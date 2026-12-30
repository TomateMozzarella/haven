pub mod protocol;
pub mod transport;

pub use protocol::{DaemonEvent, DaemonStatusInfo, IpcRequest, IpcResponse, UpdateProgressEvent};
pub use transport::{
    bind_listener, cleanup_stale_socket, ipc_socket_name, scoped_windows_pipe_name, send_request,
    subscribe_events, MAX_IPC_LINE_BYTES,
};
