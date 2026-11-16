//! The two descriptions a call needs: ours (one G.711 audio stream at an address) and
//! what the other side's says about where its audio goes.

use std::net::{IpAddr, SocketAddr};

/// The two codecs every phone network speaks. Both are 8 kHz, which is the rate of the
/// audio stream, so nothing is resampled here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Pcmu,
    Pcma,
}

impl Codec {
    pub fn payload_type(self) -> u8 {
        match self {
            Codec::Pcmu => 0,
            Codec::Pcma => 8,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Codec::Pcmu => "PCMU",
            Codec::Pcma => "PCMA",
        }
    }

    fn from_payload_type(pt: &str) -> Option<Self> {
        match pt {
            "0" => Some(Codec::Pcmu),
            "8" => Some(Codec::Pcma),
            _ => None,
        }
    }
}

/// Where the other side receives audio, and in which codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remote {
    pub addr: SocketAddr,
    pub codec: Codec,
}

fn describe(ip: IpAddr, port: u16, codecs: &[Codec]) -> String {
    let family = if ip.is_ipv4() { "IP4" } else { "IP6" };
    let formats: Vec<String> = codecs.iter().map(|c| c.payload_type().to_string()).collect();
    let mut sdp = format!(
        "v=0\r\no=- {id} {id} IN {family} {ip}\r\ns=Axon\r\nc=IN {family} {ip}\r\nt=0 0\r\n\
         m=audio {port} RTP/AVP {}\r\n",
        formats.join(" "),
        id = axon_kernel::envelope::now_ms(),
    );
    for c in codecs {
        sdp.push_str(&format!("a=rtpmap:{} {}/8000\r\n", c.payload_type(), c.name()));
    }
    sdp.push_str("a=ptime:20\r\na=sendrecv\r\n");
    sdp
}

/// What we send with a call we place.
pub fn offer(ip: IpAddr, port: u16) -> String {
    describe(ip, port, &[Codec::Pcmu, Codec::Pcma])
}

/// What we send when we answer, in the codec picked from the caller's offer.
pub fn answer(ip: IpAddr, port: u16, codec: Codec) -> String {
    describe(ip, port, &[codec])
}

/// Reads the other side's description: the first audio stream that is not refused, its
/// address, and the first codec in it that we speak.
pub fn remote(body: &[u8]) -> Result<Remote, String> {
    let session = sdp_types::Session::parse(body).map_err(|e| format!("unreadable SDP: {e}"))?;
    let media = session
        .medias
        .iter()
        .find(|m| m.media == "audio" && m.port != 0)
        .ok_or("the other side offers no audio")?;
    let connection = media
        .connections
        .first()
        .or(session.connection.as_ref())
        .ok_or("the other side gives no address for its audio")?;
    // An address may carry a TTL (`224.2.1.1/127`).
    let ip: IpAddr = connection
        .connection_address
        .split('/')
        .next()
        .unwrap_or_default()
        .parse()
        .map_err(|_| format!("not an address: {}", connection.connection_address))?;
    let codec = media
        .fmt
        .split_whitespace()
        .find_map(Codec::from_payload_type)
        .ok_or("the other side speaks neither PCMU nor PCMA")?;
    Ok(Remote {
        addr: SocketAddr::new(ip, media.port),
        codec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_description_reads_back() {
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        let r = remote(offer(ip, 40000).as_bytes()).unwrap();
        assert_eq!(r.addr, "192.0.2.7:40000".parse().unwrap());
        assert_eq!(r.codec, Codec::Pcmu);
        let r = remote(answer(ip, 40002, Codec::Pcma).as_bytes()).unwrap();
        assert_eq!((r.addr.port(), r.codec), (40002, Codec::Pcma));
    }

    #[test]
    fn a_carrier_description_with_extra_codecs_and_a_media_level_address() {
        let sdp = "v=0\r\no=root 1 1 IN IP4 198.51.100.1\r\ns=call\r\nt=0 0\r\n\
                   m=video 0 RTP/AVP 96\r\n\
                   m=audio 18000 RTP/AVP 18 8 0 101\r\nc=IN IP4 198.51.100.9\r\n\
                   a=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\n";
        let r = remote(sdp.as_bytes()).unwrap();
        assert_eq!(r.addr, "198.51.100.9:18000".parse().unwrap());
        assert_eq!(r.codec, Codec::Pcma, "the first one we speak, in the order offered");
    }

    #[test]
    fn nothing_we_can_speak_is_an_error() {
        let sdp = "v=0\r\no=- 1 1 IN IP4 198.51.100.1\r\ns=-\r\nc=IN IP4 198.51.100.1\r\nt=0 0\r\n\
                   m=audio 18000 RTP/AVP 18 96\r\n";
        assert!(remote(sdp.as_bytes()).unwrap_err().contains("PCMU"));
        assert!(remote(b"not sdp").is_err());
    }
}
