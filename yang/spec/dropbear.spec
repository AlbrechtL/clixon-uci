package dropbear
description The SSH server dropbear.
section dropbear  An SSH server instance.
  enable          bool      Whether this instance runs.
  Port            uint16    TCP port.
  Interface                 Logical interface to listen on; all if unset.
  DirectInterface           Network device to listen on.
  PasswordAuth    bool      Whether passwords may be used.
  RootPasswordAuth bool     Whether root may log in with a password.
  RootLogin       bool      Whether root may log in.
  GatewayPorts    bool      Whether remote hosts may connect to forwarded ports.
  BannerFile                File shown before login.
  IdleTimeout     uint32    Seconds before an idle session is closed.
  KeepAlive       uint32    Seconds between keepalive messages.
  SSHKeepAlive    uint32    Seconds between SSH keepalive messages.
  MaxAuthTries    uint32    Authentication attempts per connection.
  RecvWindowSize  uint32    Receive window size.
  mdns            bool      Whether to announce the service by mDNS.
  verbose         bool      Verbose logging.
  keyfile         list      Host key files.
