use native::{bind_socks, Bridge, DEFAULT_SOCKS_PORT};

#[tokio::main]
async fn main() {
    // Usage: native [config.conf] [--forward] [--socks-port <port>]
    let mut config_path = "cachy3-CA-1208.conf".to_string();
    let mut port_forwarding = false;
    let mut socks_port = DEFAULT_SOCKS_PORT;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--forward" {
            port_forwarding = true;
        } else if arg == "--socks-port" {
            let port = args.next().and_then(|p| p.parse::<u16>().ok());
            socks_port = port.expect("--socks-port needs a port number");
        } else {
            config_path = arg;
        }
    }

    let socks = bind_socks(socks_port).await.unwrap_or_else(|e| {
        eprintln!("{e:#}");
        std::process::exit(1);
    });
    let socks_addr = socks.local_addr().expect("bound listener has an address");
    let conf = ini::Ini::load_from_file(&config_path).unwrap_or_else(|e| {
        eprintln!("failed to load WireGuard config {config_path}: {e}");
        std::process::exit(1);
    });
    // The CLI's client is set up by hand: it listens on the public port and announces it.
    let (forward_to, listening) = tokio::sync::watch::channel(None);
    let listening = port_forwarding.then_some(listening);
    let mut bridge = match Bridge::start(conf, listening, socks).await {
        Ok(bridge) => bridge,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    };
    println!("SOCKS5 server listening on {socks_addr}");
    // With --forward, the mapping is printed when the server grants it.
    if let Some(mut mapping) = bridge.mapping.clone() {
        tokio::spawn(async move {
            loop {
                let port = mapping
                    .borrow_and_update()
                    .as_ref()
                    .ok()
                    .map(|m| m.tcp_port);
                if let Some(port) = port.filter(|p| Some(*p) != *forward_to.borrow()) {
                    println!(
                        "The client must listen on 127.0.0.1:{port} and announce port {port}."
                    );
                    forward_to.send_replace(Some(port));
                }
                if mapping.changed().await.is_err() {
                    return;
                }
            }
        });
    }
    eprintln!("{} stopped", bridge.wait().await);
}
