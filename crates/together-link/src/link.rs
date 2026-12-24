//! The connection of two friends (ADR-0009). They got to know each other once with a code and
//! recognise each other by their keys from then on. Nobody else gets an answer.

use crate::order::{Item, Order, Out};
use crate::speed::Speed;
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::{
    presets, Connection, ConnectionError, QuicTransportConfig, RecvStream, SendStream,
};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

const ALPN: &[u8] = b"together/camera/1";
const VERSION: u8 = 1;
/// Largest picture that is accepted, so that nobody fills the memory.
const LARGEST: usize = 2 << 20;
const META: usize = 1 << 12;
/// Pictures on their way at the same time, whatever the line is like.
const ON_THE_WAY: usize = 40;
/// When the network is not ready.
const NO_NETWORK: Duration = Duration::from_secs(5);
/// A friend who says nothing for this long is gone.
const SILENT: Duration = Duration::from_secs(8);
/// So long two computers may look for the direct way before the user hears about it.
const SEARCH: Duration = Duration::from_secs(12);
/// Pauses between attempts to reach the friend.
const AGAIN: [u64; 5] = [1, 2, 4, 8, 15];
/// The same with a code. The friend may have made it a moment ago: it takes some seconds until
/// others can find a computer that is new on the network.
const JOIN_AGAIN: [u64; 6] = [3, 3, 3, 5, 8, 15];
/// Told to somebody who may not come in.
const NO: u32 = 1;

/// Our own key. Whoever has it can pretend to be us, so it stays on this computer.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl Key {
    pub fn new() -> Key {
        Key(SecretKey::generate().to_bytes())
    }

    pub fn from_text(s: &str) -> Option<Key> {
        read(s).map(Key)
    }

    /// For the settings of this user.
    pub fn to_text(&self) -> String {
        write(&self.0)
    }

    pub fn friend(&self) -> Friend {
        Friend(*SecretKey::from_bytes(&self.0).public().as_bytes())
    }
}

impl Default for Key {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(secret)")
    }
}

/// What others may know: the public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Friend([u8; 32]);

impl Friend {
    pub fn from_text(s: &str) -> Option<Friend> {
        let f = Friend(read(s)?);
        f.id().map(|_| f)
    }

    pub fn to_text(self) -> String {
        write(&self.0)
    }

    fn id(self) -> Option<EndpointId> {
        EndpointId::from_bytes(&self.0).ok()
    }
}

fn write(b: &[u8]) -> String {
    data_encoding::BASE32_NOPAD.encode(b).to_lowercase()
}

fn read<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.to_uppercase();
    let v = data_encoding::BASE32_NOPAD.decode(s.as_bytes()).ok()?;
    v.try_into().ok()
}

/// Good for one friend, once.
type Ticket = [u8; 10];
const CODE: &str = "together-";

fn code(me: Friend, ticket: &Ticket) -> String {
    let all: Vec<u8> = me.0.iter().chain(ticket).copied().collect();
    format!("{CODE}{}", write(&all))
}

/// Finds the code in what was pasted, with whatever people send around it.
fn uncode(s: &str) -> Option<(Friend, Ticket)> {
    let s = s.to_lowercase();
    let rest = &s[s.find(CODE)? + CODE.len()..];
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
    let all: [u8; 42] = read(&rest[..end.unwrap_or(rest.len())])?;
    let friend = Friend(all[..32].try_into().ok()?);
    friend.id()?;
    Some((friend, all[32..].try_into().ok()?))
}

/// A compressed picture and what belongs to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Readable without the ones before it.
    pub whole: bool,
    /// For the other program: where the head is, what is worn.
    pub meta: Vec<u8>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// Send this code to the friend.
    Invite(String),
    /// Remember this friend.
    Met(Friend),
    /// The code was wrong or used already.
    NotMet,
    /// The friend who sent the code is not there yet; it goes on by itself.
    NotThere,
    /// Connected; `direct`: without a server in between.
    Up {
        direct: bool,
    },
    /// The pictures go directly now, or have to take the way through a server for longer.
    Way {
        direct: bool,
    },
    Down,
    Frame(Frame),
    /// The friend turned the camera off.
    Dark,
    /// The next picture has to be a whole one.
    Whole,
}

pub type Hear = Arc<dyn Fn(News) + Send + Sync>;

enum Do {
    Invite,
    Join(String),
    Forget,
    Send(Frame),
    Dark,
    AskWhole,
    Stop,
}

/// Where the other computer is looked for.
#[derive(Clone)]
pub enum Reach {
    Internet,
    /// Only within this program: for tests.
    Here(MemoryLookup),
    /// Over the internet, but never directly, and through this HTTP proxy: for tests.
    Behind(RelayUrl),
}

/// The speed of the open line, `None` without one.
type Shared = Arc<Mutex<Option<Speed>>>;

fn lock(s: &Shared) -> MutexGuard<'_, Option<Speed>> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Link {
    tx: UnboundedSender<Do>,
    speed: Shared,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Link {
    /// Connects to `friend` whenever that is possible, until it is dropped. `hear` is called on
    /// the thread of the link and must not wait. `code`: an invitation from an earlier time that
    /// nobody has used yet, an own one or one of somebody else.
    pub fn start(
        key: Key,
        friend: Option<Friend>,
        code: Option<&str>,
        reach: Reach,
        hear: Hear,
    ) -> Option<Link> {
        let code = code.and_then(uncode);
        let (tx, rx) = mpsc::unbounded_channel();
        let speed = Shared::default();
        let its = speed.clone();
        let thread = std::thread::Builder::new()
            .name("together-link".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                if let Ok(rt) = rt {
                    rt.block_on(live(key, friend, code, reach, hear, rx, its));
                    // Whatever still looks for something must not hold the program up.
                    rt.shutdown_timeout(Duration::from_millis(200));
                }
            })
            .ok()?;
        Some(Link {
            tx,
            speed,
            thread: Some(thread),
        })
    }

    /// The code in this text, without what is around it, and who made it.
    pub fn code_in(text: &str) -> Option<(String, Friend)> {
        uncode(text).map(|(f, t)| (code(f, &t), f))
    }

    /// Asks for a code. It stays the same until somebody uses it.
    pub fn invite(&self) {
        let _ = self.tx.send(Do::Invite);
    }

    pub fn join(&self, code: &str) {
        let _ = self.tx.send(Do::Join(code.into()));
    }

    pub fn forget(&self) {
        let _ = self.tx.send(Do::Forget);
    }

    /// For the thread that makes the pictures.
    pub fn outbox(&self) -> Outbox {
        Outbox(self.tx.clone(), self.speed.clone())
    }
}

/// What goes to the friend. Without a connection it goes nowhere.
#[derive(Clone)]
pub struct Outbox(UnboundedSender<Do>, Shared);

impl Outbox {
    /// Bits a second for the next picture, or `None` if it should not be made at all: nobody is
    /// there, or too much is still on its way. A picture that was never compressed is not missed
    /// by those that follow.
    pub fn room(&self) -> Option<u32> {
        let speed = lock(&self.1);
        let s = speed.as_ref()?;
        s.room(Instant::now()).then(|| s.bits())
    }

    pub fn send(&self, f: Frame) {
        let _ = self.0.send(Do::Send(f));
    }

    /// Bits a second the line carries now, `None` without a connection.
    pub fn bits(&self) -> Option<u32> {
        lock(&self.1).as_ref().map(Speed::bits)
    }

    /// The camera was turned off.
    pub fn dark(&self) {
        let _ = self.0.send(Do::Dark);
    }

    /// The next picture of the friend shall be a whole one.
    pub fn ask_whole(&self) {
        let _ = self.0.send(Do::AskWhole);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.tx.send(Do::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What happens on the network.
enum Net {
    /// Somebody stands at the door.
    Knock(Connection),
    /// Nobody opened, or the wrong one did.
    Closed,
    /// The same with a code. True: they said no.
    NotJoined(bool),
    Friend(Connection, How),
    Gone(usize),
}

/// How a friend got connected.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    Known,
    /// They came with our ticket.
    Guest,
    /// We came with theirs.
    Joined,
}

async fn bind(key: &Key, reach: &Reach) -> Result<Endpoint, ()> {
    let quic = QuicTransportConfig::builder()
        .max_idle_timeout(SILENT.try_into().ok())
        .keep_alive_interval(SILENT / 4)
        .build();
    let b = match reach {
        Reach::Internet => Endpoint::builder(presets::N0),
        Reach::Here(lookup) => Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .address_lookup(lookup.clone()),
        Reach::Behind(proxy) => Endpoint::builder(presets::N0)
            .clear_ip_transports()
            .proxy_url((**proxy).clone()),
    };
    let b = b.secret_key(SecretKey::from_bytes(&key.0));
    let b = b.alpns(vec![ALPN.to_vec()]).transport_config(quic);
    b.bind().await.map_err(drop)
}

async fn live(
    key: Key,
    mut friend: Option<Friend>,
    mut code_then: Option<(Friend, Ticket)>,
    reach: Reach,
    hear: Hear,
    mut rx: UnboundedReceiver<Do>,
    speed: Shared,
) {
    let ep = loop {
        match bind(&key, &reach).await {
            Ok(ep) => break ep,
            Err(()) => {
                let again = tokio::time::Instant::now() + NO_NETWORK;
                loop {
                    tokio::select! {
                        () = tokio::time::sleep_until(again) => break,
                        d = rx.recv() => match d {
                            None | Some(Do::Stop) => return,
                            Some(Do::Invite | Do::Join(_)) => hear(News::NotMet),
                            Some(Do::Forget) => (friend, code_then) = (None, None),
                            Some(_) => {}
                        }
                    }
                }
            }
        }
    };
    if let Reach::Here(lookup) = &reach {
        lookup.add_endpoint_info(ep.addr());
    }
    let (net_tx, mut net) = mpsc::unbounded_channel::<Net>();
    let door = {
        let (ep, tx) = (ep.clone(), net_tx.clone());
        tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let hello = tokio::time::timeout(SILENT, incoming);
                    if let Ok(Ok(c)) = hello.await {
                        let _ = tx.send(Net::Knock(c));
                    }
                });
            }
        })
    };
    let me = key.friend();
    let (mine, theirs) = (
        |c: &(Friend, Ticket)| c.0 == me,
        |c: &(Friend, Ticket)| c.0 != me,
    );
    let mut ticket: Option<Ticket> = code_then.filter(mine).map(|c| c.1);
    let mut joining = code_then.filter(theirs);
    let (mut join_busy, mut join_tries) = (false, 0);
    let mut join_at = tokio::time::Instant::now();
    let mut line: Option<Line> = None;
    let mut count = 0;
    let mut tries = 0;
    let mut dialing = false;
    let mut dial_at = tokio::time::Instant::now();
    loop {
        // One of the two calls, so that they do not call past each other.
        let caller = friend.filter(|f| me.0 < f.0 && line.is_none() && !dialing);
        tokio::select! {
            () = tokio::time::sleep_until(dial_at), if caller.is_some() => {
                dialing = true;
                call(&ep, caller.unwrap_or(me), None, net_tx.clone());
            }
            () = tokio::time::sleep_until(join_at), if joining.is_some() && !join_busy => {
                if let Some((f, t)) = joining {
                    join_busy = true;
                    call(&ep, f, Some(t), net_tx.clone());
                }
            }
            d = rx.recv() => match d {
                None | Some(Do::Stop) => break,
                Some(Do::Invite) => {
                    let t = *ticket.get_or_insert_with(|| {
                        let t = SecretKey::generate().to_bytes();
                        std::array::from_fn(|i| t[i])
                    });
                    hear(News::Invite(code(me, &t)));
                }
                Some(Do::Join(s)) => match uncode(&s).filter(|(f, _)| *f != me) {
                    new @ Some(_) if new != joining => {
                        (joining, join_tries) = (new, 0);
                        join_at = tokio::time::Instant::now();
                    }
                    Some(_) => {}
                    None => hear(News::NotMet),
                },
                Some(Do::Forget) => {
                    (friend, ticket, joining) = (None, None, None);
                    if line.take().is_some() {
                        *lock(&speed) = None;
                        hear(News::Down);
                    }
                }
                Some(Do::Send(f)) => {
                    if line.as_ref().is_some_and(|l| !l.send(f)) {
                        hear(News::Whole);
                    }
                }
                Some(Do::Dark) => {
                    if let Some(l) = &line {
                        l.tell(DARK);
                    }
                }
                Some(Do::AskWhole) => {
                    if let Some(l) = &line {
                        l.tell(WHOLE);
                    }
                }
            },
            n = net.recv() => match n {
                None => break,
                Some(Net::Knock(c)) => {
                    let known = friend.is_some_and(|f| f.id() == Some(c.remote_id()));
                    let (t, tx) = (ticket, net_tx.clone());
                    tokio::spawn(async move {
                        let open = tokio::time::timeout(SILENT, answer(&c, known, t));
                        match open.await {
                            Ok(Some(how)) => drop(tx.send(Net::Friend(c, how))),
                            _ => c.close(NO.into(), b"no"),
                        }
                    });
                }
                Some(Net::Closed) => {
                    dialing = false;
                    let pause = AGAIN[tries.min(AGAIN.len() - 1)];
                    tries += 1;
                    dial_at = tokio::time::Instant::now() + Duration::from_secs(pause);
                }
                Some(Net::NotJoined(refused)) => {
                    join_busy = false;
                    let pause = JOIN_AGAIN[join_tries.min(JOIN_AGAIN.len() - 1)];
                    join_tries += 1;
                    join_at = tokio::time::Instant::now() + Duration::from_secs(pause);
                    if refused && joining.take().is_some() {
                        hear(News::NotMet);
                    } else if joining.is_some() && join_tries == JOIN_AGAIN.len() {
                        hear(News::NotThere);
                    }
                }
                Some(Net::Friend(c, how)) => {
                    let f = Friend(*c.remote_id().as_bytes());
                    let expected = match how {
                        How::Known => friend == Some(f),
                        // Whoever used the ticket first: nobody else can use it.
                        How::Guest => ticket.take().is_some(),
                        How::Joined => {
                            join_busy = false;
                            joining.take_if(|j| j.0 == f).is_some()
                        }
                    };
                    if !expected {
                        c.close(NO.into(), b"no");
                        continue; // forgotten meanwhile
                    }
                    if how != How::Known {
                        (friend, ticket, joining) = (Some(f), None, None);
                        hear(News::Met(f));
                    }
                    (dialing, tries) = (false, 0);
                    count += 1;
                    let direct = direct(&c);
                    *lock(&speed) = Some(Speed::new(direct));
                    let of = speed.clone();
                    line = Some(Line::new(c, count, hear.clone(), net_tx.clone(), of));
                    hear(News::Up { direct });
                    hear(News::Whole);
                }
                Some(Net::Gone(n)) => {
                    if line.as_ref().is_some_and(|l| l.number == n) {
                        line = None;
                        *lock(&speed) = None;
                        hear(News::Down);
                        dial_at = tokio::time::Instant::now() + Duration::from_millis(300);
                    }
                }
            },
        }
    }
    drop(line);
    door.abort();
    let _ = tokio::time::timeout(Duration::from_millis(800), ep.close()).await;
}

/// Calls a friend once, with a ticket for the first time.
fn call(ep: &Endpoint, f: Friend, ticket: Option<Ticket>, tx: UnboundedSender<Net>) {
    let Some(id) = f.id() else { return };
    let ep = ep.clone();
    tokio::spawn(async move {
        let c = tokio::time::timeout(Duration::from_secs(20), once(&ep, id, ticket)).await;
        let _ = tx.send(match (c, ticket) {
            (Ok(Ok(c)), None) => Net::Friend(c, How::Known),
            (Ok(Ok(c)), Some(_)) => Net::Friend(c, How::Joined),
            (_, None) => Net::Closed,
            (c, Some(_)) => Net::NotJoined(matches!(c, Ok(Err(true)))),
        });
    });
}

/// One call. `Err(true)`: somebody was there and said no.
async fn once(ep: &Endpoint, id: EndpointId, ticket: Option<Ticket>) -> Result<Connection, bool> {
    let c = ep
        .connect(EndpointAddr::new(id), ALPN)
        .await
        .map_err(|_| false)?;
    let ask = async {
        let (mut send, mut recv) = c.open_bi().await.ok()?;
        let mut hello = vec![VERSION, u8::from(ticket.is_some())];
        hello.extend(ticket.unwrap_or_default());
        send.write_all(&hello).await.ok()?;
        send.finish().ok()?;
        recv.read_to_end(1).await.ok()
    };
    match ask.await {
        Some(yes) if yes == [VERSION] => Ok(c),
        _ => {
            let no =
                |e| matches!(e, ConnectionError::ApplicationClosed(a) if a.error_code == NO.into());
            Err(c.close_reason().is_some_and(no))
        }
    }
}

/// Opens for a friend or for the holder of the ticket.
async fn answer(c: &Connection, known: bool, ticket: Option<Ticket>) -> Option<How> {
    let (mut send, mut recv) = c.accept_bi().await.ok()?;
    let hello = recv.read_to_end(12).await.ok()?;
    let [VERSION, with, theirs @ ..] = hello.as_slice() else {
        return None;
    };
    // Compared without telling by the time how much of it was right.
    let fits = ticket.is_some_and(|t| {
        let same = theirs.len() == t.len();
        same && theirs.iter().zip(t).fold(0, |a, (x, y)| a | (x ^ y)) == 0
    });
    let fresh = *with == 1 && fits;
    if !fresh && !known {
        return None;
    }
    send.write_all(&[VERSION]).await.ok()?;
    send.finish().ok()?;
    Some(if fresh { How::Guest } else { How::Known })
}

const FRAME: u8 = 1;
const WHOLE: u8 = 2;
const DARK: u8 = 3;

/// An open connection. Dropping it hangs up.
struct Line {
    c: Connection,
    number: usize,
    next: AtomicU32,
    speed: Shared,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Line {
    fn new(
        c: Connection,
        number: usize,
        hear: Hear,
        net: UnboundedSender<Net>,
        speed: Shared,
    ) -> Line {
        let (tx, rx) = mpsc::unbounded_channel();
        let way = tokio::spawn(watch(c.clone(), hear.clone(), speed.clone()));
        let incoming = tokio::spawn(receive(c.clone(), tx, hear.clone()));
        let order = tokio::spawn(order(c.clone(), rx, hear));
        let end = {
            let c = c.clone();
            tokio::spawn(async move {
                c.closed().await;
                let _ = net.send(Net::Gone(number));
            })
        };
        Line {
            c,
            number,
            next: AtomicU32::new(0),
            speed,
            tasks: vec![way, incoming, order, end],
        }
    }

    /// False: it was left out, and the next one has to be whole.
    fn send(&self, f: Frame) -> bool {
        let way = lock(&self.speed).as_ref().map_or(0, Speed::on_the_way);
        if way >= ON_THE_WAY || f.meta.len() > META {
            return false;
        }
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let mut b = Vec::with_capacity(f.data.len() + f.meta.len() + 8);
        b.push(FRAME);
        b.extend(n.to_le_bytes());
        b.push(u8::from(f.whole));
        b.extend((f.meta.len() as u16).to_le_bytes());
        b.extend(&f.meta);
        b.extend(&f.data);
        if let Some(s) = &mut *lock(&self.speed) {
            s.sent(n, b.len(), Instant::now());
        }
        let (c, speed) = (self.c.clone(), self.speed.clone());
        tokio::spawn(async move {
            // Older ones first: they are of no use after the others.
            let older = -((n & 0x3FFF_FFFF) as i32) - 1;
            let arrived = match write_all(&c, &b, older).await {
                Some(s) => s.stopped().await.is_ok(),
                None => false,
            };
            if let Some(s) = &mut *lock(&speed) {
                s.done(n, arrived, Instant::now());
            }
        });
        true
    }

    fn tell(&self, what: u8) {
        let c = self.c.clone();
        tokio::spawn(async move { drop(write_all(&c, &[what], 0).await) });
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.c.close(0u32.into(), b"bye");
        self.tasks.iter().for_each(|t| t.abort());
    }
}

fn direct(c: &Connection) -> bool {
    c.paths().iter().any(|p| p.is_selected() && p.is_ip())
}

/// Most connections begin at a server and find the direct way after some seconds.
async fn watch(c: Connection, hear: Hear, speed: Shared) {
    let (mut now, mut told, mut since) = (direct(&c), true, Instant::now());
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let new = direct(&c);
        if new != now {
            (now, since) = (new, Instant::now());
            if let Some(s) = &mut *lock(&speed) {
                s.other_way(new);
            }
        }
        if now != told && (now || since.elapsed() > SEARCH) {
            told = now;
            hear(News::Way { direct: now });
        }
    }
}

async fn write_all(c: &Connection, b: &[u8], priority: i32) -> Option<SendStream> {
    let mut s = c.open_uni().await.ok()?;
    s.set_priority(priority).ok()?;
    s.write_all(b).await.ok()?;
    s.finish().ok()?;
    Some(s)
}

async fn receive(c: Connection, tx: UnboundedSender<Item<Frame>>, hear: Hear) {
    while let Ok(s) = c.accept_uni().await {
        let (tx, hear) = (tx.clone(), hear.clone());
        tokio::spawn(async move {
            match message(s).await {
                Some(Message::Frame(i)) => drop(tx.send(i)),
                Some(Message::Whole) => hear(News::Whole),
                Some(Message::Dark) => hear(News::Dark),
                None => {}
            }
        });
    }
}

enum Message {
    Frame(Item<Frame>),
    Whole,
    Dark,
}

async fn message(mut s: RecvStream) -> Option<Message> {
    let b = s.read_to_end(LARGEST).await.ok()?;
    parse(&b)
}

fn parse(b: &[u8]) -> Option<Message> {
    match b {
        [WHOLE] => Some(Message::Whole),
        [DARK] => Some(Message::Dark),
        [FRAME, a, b, c, d, whole, m, n, rest @ ..] => {
            let meta = usize::from(u16::from_le_bytes([*m, *n]));
            if meta > META || meta > rest.len() {
                return None;
            }
            let (meta, data) = rest.split_at(meta);
            Some(Message::Frame(Item {
                number: u32::from_le_bytes([*a, *b, *c, *d]),
                whole: *whole != 0,
                it: Frame {
                    whole: *whole != 0,
                    meta: meta.to_vec(),
                    data: data.to_vec(),
                },
            }))
        }
        _ => None,
    }
}

async fn order(c: Connection, mut rx: UnboundedReceiver<Item<Frame>>, hear: Hear) {
    let mut order = Order::default();
    loop {
        let due = order.due().unwrap_or_else(|| Instant::now() + SILENT);
        let out = tokio::select! {
            i = rx.recv() => match i {
                Some(i) => {
                    if let Some(p) = c.paths().iter().find(|p| p.is_selected()) {
                        order.way(p.rtt());
                    }
                    order.add(i, Instant::now())
                }
                None => return,
            },
            () = tokio::time::sleep_until(due.into()) => order.ready(Instant::now()),
        };
        for o in out {
            match o {
                Out::Ready(f) => hear(News::Frame(f)),
                Out::Broken => {
                    let _ = write_all(&c, &[WHOLE], 0).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_survives_the_chat() {
        let me = Key::new().friend();
        let c = code(me, &[7; 10]);
        assert!(c.len() < 90 && c.starts_with(CODE));
        let sent = format!("вот код: **{}** :)", c.to_uppercase());
        assert_eq!(uncode(&sent), Some((me, [7; 10])));
        for bad in ["", "together-", "together-abc", &c[..c.len() - 4]] {
            assert_eq!(uncode(bad), None, "{bad}");
        }
        assert_eq!(Friend::from_text(&me.to_text()), Some(me));
        let k = Key::new();
        assert_eq!(Key::from_text(&k.to_text()), Some(k.clone()));
        assert_eq!(format!("{k:?}"), "Key(secret)");
    }

    #[test]
    fn broken_messages_are_dropped() {
        assert!(parse(&[]).is_none() && parse(&[9]).is_none() && parse(&[FRAME, 1]).is_none());
        assert!(parse(&[FRAME, 0, 0, 0, 0, 1, 255, 255, 1, 2]).is_none());
        assert!(
            parse(&[FRAME, 0, 0, 0, 0, 1, 3, 0, 1, 2]).is_none(),
            "too short"
        );
        let Some(Message::Frame(f)) = parse(&[FRAME, 5, 0, 0, 0, 1, 2, 0, 8, 9, 1, 2, 3]) else {
            panic!("a frame");
        };
        assert_eq!((f.number, f.whole), (5, true));
        assert_eq!((f.it.meta, f.it.data), (vec![8, 9], vec![1, 2, 3]));
    }
}
