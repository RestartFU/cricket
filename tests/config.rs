use cricket::Config;

#[test]
fn dragonfly_toml() -> anyhow::Result<()> {
    let mut cfg: Config = toml::from_str(
        r#"
[Network.NetherNet]
UDPPorts="19000-19010"
PublicIP="127.0.0.1"
[Players]
MaximumChunkRadius=9
"#,
    )?;
    cfg.validate()?;
    assert_eq!(cfg.players.maximum_chunk_radius, 9);
    let net = &mut cfg.network.nethernet;
    assert_eq!(net.port_range()?, (19000, 19010));
    net.include_loopback = true;
    assert!(net.port_range().is_err());
    net.udp_ports = "19000".into();
    assert_eq!(net.port_range()?, (19000, 19000));
    net.public_ip = "::1".into();
    assert!(net.port_range().is_err());
    net.include_loopback = false;
    assert!(net.port_range().is_ok());
    for port in ["-", "0-50", "65536", "500-10"] {
        net.udp_ports = port.into();
        assert!(net.port_range().is_err());
    }
    Ok(())
}
