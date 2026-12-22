//! The images that messages refer to on the web. They are only asked for once the user wants to
//! see them, because asking tells the sender that the message was opened. No cookies, no
//! referrer, and never an address inside the user's own network.

use std::{
    net::{IpAddr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, Weak},
    time::Duration,
};

use sha2::{Digest as _, Sha256};
use ureq::{
    Agent,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

const AT_ONCE: usize = 8;
const LARGEST: u64 = 20_000_000;
/// The oldest images go when the folder is larger than this at the start.
const ROOM: u64 = 300_000_000;

pub struct Image {
    pub kind: String,
    pub bytes: Vec<u8>,
}

type Answer = Box<dyn FnOnce(Option<Image>) + Send>;

/// Its threads end when this is dropped.
pub struct Images(Arc<Shared>);

struct Shared {
    folder: PathBuf,
    agent: Agent,
    /// The last one is next: it is for the message that is open now.
    waiting: Mutex<Vec<(String, Answer)>>,
    added: Condvar,
}

impl Images {
    /// Keeps what it downloads in the folder. `anywhere` also allows this computer and its
    /// network, for tests.
    pub fn new(folder: PathBuf, anywhere: bool) -> Self {
        let config = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent("Mozilla/5.0")
            .build();
        let shared = Arc::new(Shared {
            folder,
            agent: Agent::with_parts(config, DefaultConnector::default(), Outside { anywhere }),
            waiting: Default::default(),
            added: Condvar::new(),
        });
        for ix in 0..AT_ONCE {
            let shared = Arc::downgrade(&shared);
            std::thread::Builder::new()
                .name("mail-image".into())
                .spawn(move || {
                    if ix == 0
                        && let Some(shared) = shared.upgrade()
                    {
                        let _ = prune(&shared.folder, ROOM);
                    }
                    work(&shared);
                })
                .expect("the system can start threads");
        }
        Self(shared)
    }

    /// Answers from another thread, with nothing if there is no such image.
    pub fn get(&self, url: String, answer: impl FnOnce(Option<Image>) + Send + 'static) {
        self.0.waiting.lock().unwrap().push((url, Box::new(answer)));
        self.0.added.notify_one();
    }

    /// Forgets all images.
    pub fn clear(&self) {
        let _ = prune(&self.0.folder, 0);
    }
}

fn work(shared: &Weak<Shared>) {
    while let Some(shared) = shared.upgrade() {
        let waiting = shared.waiting.lock().unwrap();
        // Looks up now and then to see whether the app still wants images.
        let (mut waiting, _) = shared
            .added
            .wait_timeout_while(waiting, Duration::from_secs(5), |waiting| {
                waiting.is_empty()
            })
            .unwrap();
        let next = waiting.pop();
        drop(waiting);
        if let Some((url, answer)) = next {
            answer(shared.get(&url));
        }
    }
}

impl Shared {
    fn get(&self, url: &str) -> Option<Image> {
        let name: String = Sha256::digest(url)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let file = self.folder.join(name);
        if let Ok(kept) = std::fs::read(&file)
            && let Some(end) = kept.iter().position(|&byte| byte == b'\n')
        {
            return Some(Image {
                kind: String::from_utf8_lossy(&kept[..end]).into(),
                bytes: kept[end + 1..].to_vec(),
            });
        }
        let image = self.download(url)?;
        // Without room on the disk it can still be shown. Two threads may write the same image,
        // so each writes a file of its own first.
        let part = file.with_extension(format!("{:?}", std::thread::current().id()));
        let kept = [image.kind.as_bytes(), b"\n", &image.bytes].concat();
        let _ = std::fs::create_dir_all(&self.folder)
            .and_then(|()| std::fs::write(&part, kept))
            .and_then(|()| std::fs::rename(&part, &file));
        Some(image)
    }

    fn download(&self, url: &str) -> Option<Image> {
        let request = self.agent.get(url).header("Accept", "image/*");
        let mut response = request.call().ok()?;
        let kind = response.headers().get("content-type")?.to_str().ok()?;
        let kind = kind.to_ascii_lowercase();
        if !kind.starts_with("image/") {
            return None;
        }
        let body = response.body_mut().with_config().limit(LARGEST);
        Some(Image {
            kind,
            bytes: body.read_to_vec().ok()?,
        })
    }
}

/// Deletes the oldest images until the others fit.
fn prune(folder: &Path, room: u64) -> std::io::Result<()> {
    let mut files = vec![];
    for file in std::fs::read_dir(folder)? {
        let file = file?;
        let about = file.metadata()?;
        files.push((about.modified()?, about.len(), file.path()));
    }
    files.sort_by(|a, b| b.cmp(a));
    let mut used = 0;
    for (_, size, path) in files {
        used += size;
        if used > room {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// A message must not make the app talk to the router, or to a program on this computer. This
/// also sees the addresses that a redirect leads to.
#[derive(Debug)]
struct Outside {
    anywhere: bool,
}

impl Resolver for Outside {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut allowed = self.empty();
        for address in found.iter() {
            if self.anywhere || is_outside(address.ip()) {
                allowed.push(*address);
            }
        }
        if allowed.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(allowed)
    }
}

fn is_outside(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || a == 0
                || a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => match embedded(v6) {
            Some(v4) => is_outside(v4),
            None => {
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local())
            }
        },
    }
}

/// The IPv4 address inside an IPv6 one, as itself or for a translator of the network's.
fn embedded(v6: Ipv6Addr) -> Option<IpAddr> {
    let [a, b, c, d, e, f, g, h] = v6.segments();
    let is_translated = [a, b, c, d, e, f] == [0x64, 0xff9b, 0, 0, 0, 0];
    let v4 = || std::net::Ipv4Addr::from((u32::from(g) << 16) | u32::from(h));
    let v4 = v6.to_ipv4_mapped().or(is_translated.then(v4));
    v4.map(IpAddr::V4)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read as _, Write as _},
        net::TcpListener,
        sync::mpsc::channel,
    };

    use super::*;

    #[test]
    fn stays_out_of_the_users_network() {
        for inside in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
        ] {
            assert!(!is_outside(inside.parse().unwrap()), "{inside}");
        }
        for outside in [
            "1.1.1.1",
            "100.128.0.1",
            "2606:4700::1111",
            "64:ff9b::101:101",
        ] {
            assert!(is_outside(outside.parse().unwrap()), "{outside}");
        }
    }

    /// Answers every request with this, and counts them.
    fn server(kind: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let length = stream.read(&mut request).unwrap();
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request[..length]).to_lowercase());
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nSet-Cookie: a=b\r\n\
                     Content-Length: 5\r\nConnection: close\r\n\r\nimage"
                );
            }
        });
        (origin, seen)
    }

    fn get(images: &Images, url: &str) -> Option<Vec<u8>> {
        let (send, answer) = channel();
        images.get(url.into(), move |image| {
            send.send(image.map(|image| image.bytes)).unwrap()
        });
        answer.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("images-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn asks_once_and_without_cookies() {
        let (origin, seen) = server("image/png");
        let folder = folder("once");
        let images = Images::new(folder.clone(), true);
        for path in ["/a", "/b", "/a"] {
            let image = get(&images, &format!("{origin}{path}"));
            assert_eq!(image.as_deref(), Some(&b"image"[..]));
        }
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 2);
        assert!(!requests[1].contains("cookie") && !requests[1].contains("referer"));
        images.clear();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn refuses_what_is_no_image_and_what_is_inside() {
        let (origin, _) = server("text/html");
        assert!(get(&Images::new(folder("html"), true), &origin).is_none());
        let (origin, seen) = server("image/png");
        assert!(get(&Images::new(folder("inside"), false), &origin).is_none());
        assert!(seen.lock().unwrap().is_empty());
    }
}
