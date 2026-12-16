package network
description Network devices, bridges and their VLANs, logical interfaces, routes and routing rules (netifd).
section globals  Global settings.
  ula_prefix                IPv6 ULA prefix.
  packet_steering           Packet steering: 0, 1 or 2.
  tcp_l3mdev      bool
  udp_l3mdev      bool
  netifd_loglevel uint8
  dhcp_default_duid         Default DHCPv6/DHCPv4 client DUID, hex.
section device  Network devices: bridges, 802.1Q devices, MAC VLANs, and settings of existing devices.
  name                      Device name, e.g. br-lan or lan1.
  type                      bridge, 8021q, 8021ad, macvlan, veth; unset for an existing device.
  ports           list      Bridge ports.
  ifname                    Base device of an 802.1Q device.
  vid             uint16    VLAN id of an 802.1Q device.
  macaddr                   MAC address.
  mtu             uint16
  mtu6            uint16
  txqueuelen      uint32
  ipv6            bool
  enabled         bool
  promisc         bool
  rpfilter
  acceptlocal     bool
  igmpversion     uint8
  mldversion      uint8
  stp             bool      Spanning tree on a bridge.
  forward_delay   uint8
  hello_time      uint8
  max_age         uint8
  priority        uint32
  ageing_time     uint32
  bridge_empty    bool
  igmp_snooping   bool
  multicast_querier bool
  vlan_filtering  bool
  ingress_qos_mapping list
  egress_qos_mapping list
section bridge-vlan  VLANs of a VLAN-filtering bridge.
  device                    The bridge.
  vlan            uint16    VLAN id.
  ports           list      Member ports, as name[:u][*]: u untagged, * PVID.
  local           bool      Whether the bridge itself is a member.
  alias           list
section interface  Logical interfaces.
  proto                     static, dhcp, dhcpv6, pppoe, none, ...
  device                    Network device.
  ifname                    Network device, before OpenWrt 21.02.
  auto            bool      Whether to bring it up at boot.
  disabled        bool
  ipaddr          list      IPv4 addresses, as address/prefix or with netmask.
  netmask
  gateway
  broadcast
  ip6addr         list
  ip6gw
  ip6assign       uint8
  ip6hint
  ip6class        list
  ip6ifaceid
  ip6prefix       list
  dns             list
  dns_search      list
  dns_metric      uint32
  metric          uint32
  peerdns         bool
  defaultroute    bool
  delegate        bool
  force_link      bool
  macaddr
  mtu             uint16
  hostname
  clientid
  vendorid
  reqaddress
  reqprefix
  username
  password
section route  IPv4 static routes.
  interface
  target
  netmask
  gateway
  metric          uint32
  mtu             uint16
  table
  source
  onlink          bool
  type
  proto
  disabled        bool
section route6  IPv6 static routes.
  interface
  target
  gateway
  metric          uint32
  mtu             uint16
  table
  source
  onlink          bool
  type
  proto
  disabled        bool
section rule  IPv4 routing rules.
  in
  out
  src
  dest
  ipproto
  mark
  priority        uint32
  lookup
  goto            uint32
  action
  invert          bool
  sport
  dport
  uidrange
  suppress_prefixlength uint8
  disabled        bool
section rule6  IPv6 routing rules.
  in
  out
  src
  dest
  ipproto
  mark
  priority        uint32
  lookup
  goto            uint32
  action
  invert          bool
  sport
  dport
  uidrange
  suppress_prefixlength uint8
  disabled        bool
section switch  swconfig switches.
  name
  reset           bool
  enable_vlan     bool
section switch_vlan  swconfig VLANs.
  device
  vlan            uint16
  vid             uint16
  ports
  description
section switch_port  swconfig ports.
  device
  port            uint8
  pvid            uint16
