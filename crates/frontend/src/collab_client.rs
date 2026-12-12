use std::cell::RefCell;
use std::rc::Rc;

use gloo_timers::callback::Timeout;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{CloseEvent, MessageEvent, WebSocket};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CollabMessage {
    Participants {
        users: Vec<RemoteCursor>,
    },
    CursorUpdate(RemoteCursor),
    UserJoined {
        user_id: String,
        username: String,
        color: String,
    },
    UserLeft {
        user_id: String,
    },
    DocumentState {
        content: serde_json::Value,
        version: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Reconnecting(u32),
    Failed,
}

pub fn connect_collab(document_id: &str, token: &str) -> Result<WebSocket, String> {
    let window = web_sys::window().ok_or("no window")?;
    let location = window.location();
    let protocol = location.protocol().unwrap_or_else(|_| "http:".into());
    let host = location.host().unwrap_or_else(|_| "localhost:3000".into());

    let ws_protocol = if protocol == "https:" { "wss:" } else { "ws:" };
    let url = format!(
        "{}//{}/api/v1/ws/collab/{}?token={}",
        ws_protocol, host, document_id, token
    );

    let ws = WebSocket::new(&url).map_err(|e| format!("{:?}", e))?;
    ws.set_binary_type(web_sys::BinaryType::Arraybuffer);

    Ok(ws)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemotePosition {
    pub offset: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteCursor {
    pub user_id: String,
    pub username: String,
    pub color: String,
    pub position: Option<RemotePosition>,
}

#[derive(Clone)]
pub struct CollabHandle {
    inner: Rc<RefCell<HandleInner>>,
}

struct HandleInner {
    ws: Option<WebSocket>,
    closed: bool,
    callbacks: Option<SocketCallbacks>,
    reconnect: Option<Timeout>,
}

struct SocketCallbacks {
    _message: Closure<dyn FnMut(MessageEvent)>,
    _open: Closure<dyn FnMut()>,
    _close: Closure<dyn FnMut(CloseEvent)>,
    _error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for HandleInner {
    fn drop(&mut self) {
        if let Some(socket) = self.ws.take() {
            socket.set_onclose(None);
            socket.set_onmessage(None);
            socket.set_onerror(None);
            socket.set_onopen(None);
            let _ = socket.close();
        }
    }
}

impl CollabHandle {
    /// Close explicitly without scheduling another connection after unmount.
    pub fn close(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.closed = true;
        inner.reconnect.take();
        if let Some(socket) = inner.ws.take() {
            socket.set_onclose(None);
            socket.set_onmessage(None);
            socket.set_onerror(None);
            socket.set_onopen(None);
            let _ = socket.close();
        }
        inner.callbacks.take();
    }
}

const BACKOFF_STEPS_MS: &[u32] = &[1000, 2000, 5000, 15000, 30000];
const MAX_ATTEMPTS: u32 = 12;

pub fn connect_with_reconnect(
    document_id: String,
    token: String,
    on_message: impl FnMut(CollabMessage) + 'static,
    on_state: impl FnMut(ConnectionState) + 'static,
) -> CollabHandle {
    let inner = Rc::new(RefCell::new(HandleInner {
        ws: None,
        closed: false,
        callbacks: None,
        reconnect: None,
    }));
    let on_message = Rc::new(RefCell::new(on_message));
    let on_state = Rc::new(RefCell::new(on_state));
    let attempt = Rc::new(RefCell::new(0u32));

    open_connection(
        document_id,
        token,
        inner.clone(),
        on_message,
        on_state,
        attempt,
    );

    CollabHandle { inner }
}

fn open_connection(
    document_id: String,
    token: String,
    inner: Rc<RefCell<HandleInner>>,
    on_message: Rc<RefCell<dyn FnMut(CollabMessage)>>,
    on_state: Rc<RefCell<dyn FnMut(ConnectionState)>>,
    attempt: Rc<RefCell<u32>>,
) {
    if inner.borrow().closed {
        return;
    }
    let current_attempt = *attempt.borrow();
    if current_attempt == 0 {
        (on_state.borrow_mut())(ConnectionState::Connecting);
    } else {
        (on_state.borrow_mut())(ConnectionState::Reconnecting(current_attempt));
    }

    let ws = match connect_collab(&document_id, &token) {
        Ok(ws) => ws,
        Err(_) => {
            schedule_reconnect(document_id, token, inner, on_message, on_state, attempt);
            return;
        }
    };

    let onmessage = {
        let on_message = on_message.clone();
        let inner_for_message = Rc::downgrade(&inner);
        let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |evt: MessageEvent| {
            if inner_for_message.upgrade().is_none() {
                return;
            };
            if let Some(text) = evt.data().as_string()
                && let Ok(msg) = serde_json::from_str::<CollabMessage>(&text)
            {
                (on_message.borrow_mut())(msg);
            }
        });
        ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        onmessage
    };

    let onopen = {
        let on_state = on_state.clone();
        let attempt_open = attempt.clone();
        let onopen = Closure::<dyn FnMut()>::new(move || {
            *attempt_open.borrow_mut() = 0;
            (on_state.borrow_mut())(ConnectionState::Connected);
        });
        ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));
        onopen
    };

    let onclose = {
        let document_id_cl = document_id.clone();
        let token_cl = token.clone();
        let inner_cl = Rc::downgrade(&inner);
        let on_message_cl = on_message.clone();
        let on_state_cl = on_state.clone();
        let attempt_cl = attempt.clone();
        let onclose = Closure::<dyn FnMut(CloseEvent)>::new(move |_evt: CloseEvent| {
            let Some(inner_cl) = inner_cl.upgrade() else {
                return;
            };
            schedule_reconnect(
                document_id_cl.clone(),
                token_cl.clone(),
                inner_cl.clone(),
                on_message_cl.clone(),
                on_state_cl.clone(),
                attempt_cl.clone(),
            );
        });
        ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));
        onclose
    };

    let onerror = {
        // Reconnection is driven by onclose (which always follows onerror);
        // here we only surface the failure for debugging.
        let onerror = Closure::<dyn FnMut(web_sys::Event)>::new(move |_evt: web_sys::Event| {
            web_sys::console::warn_1(&"collab websocket error".into());
        });
        ws.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        onerror
    };

    let mut state = inner.borrow_mut();
    state.ws = Some(ws);
    state.callbacks = Some(SocketCallbacks {
        _message: onmessage,
        _open: onopen,
        _close: onclose,
        _error: onerror,
    });
}

fn schedule_reconnect(
    document_id: String,
    token: String,
    inner: Rc<RefCell<HandleInner>>,
    on_message: Rc<RefCell<dyn FnMut(CollabMessage)>>,
    on_state: Rc<RefCell<dyn FnMut(ConnectionState)>>,
    attempt: Rc<RefCell<u32>>,
) {
    if inner.borrow().closed {
        return;
    }
    let next = {
        let mut a = attempt.borrow_mut();
        *a += 1;
        *a
    };
    if next > MAX_ATTEMPTS {
        (on_state.borrow_mut())(ConnectionState::Failed);
        inner.borrow_mut().ws = None;
        return;
    }
    let delay = reconnect_delay(next);
    (on_state.borrow_mut())(ConnectionState::Reconnecting(next));
    inner.borrow_mut().ws = None;

    let document_id_cl = document_id;
    let token_cl = token;
    let inner_cl = Rc::downgrade(&inner);
    let on_message_cl = on_message;
    let on_state_cl = on_state;
    let attempt_cl = attempt;
    let timeout = Timeout::new(delay, move || {
        let Some(inner_cl) = inner_cl.upgrade() else {
            return;
        };
        open_connection(
            document_id_cl,
            token_cl,
            inner_cl,
            on_message_cl,
            on_state_cl,
            attempt_cl,
        );
    });
    inner.borrow_mut().reconnect = Some(timeout);
}

fn reconnect_delay(attempt: u32) -> u32 {
    let index = ((attempt as usize).saturating_sub(1)).min(BACKOFF_STEPS_MS.len() - 1);
    BACKOFF_STEPS_MS[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_backoff_is_bounded() {
        assert_eq!(reconnect_delay(1), 1000);
        assert_eq!(reconnect_delay(3), 5000);
        assert_eq!(reconnect_delay(99), 30000);
    }

    #[test]
    fn participants_accept_the_server_cursor_shape_and_empty_replacements() {
        let msg = serde_json::json!({"type":"Participants","users":[{
            "user_id":"peer","username":"Alice","color":"blue",
            "position":{"path":["body"],"offset":12},"selection":null,"last_active":"2026-01-01T00:00:00Z"
        }]});
        let CollabMessage::Participants { users } = serde_json::from_value(msg).unwrap() else {
            panic!("expected roster")
        };
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].position.as_ref().unwrap().offset, 12);
        assert!(
            matches!(serde_json::from_str::<CollabMessage>(r#"{"type":"Participants","users":[]}"#), Ok(CollabMessage::Participants{users}) if users.is_empty())
        );
    }
}
