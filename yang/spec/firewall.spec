package firewall
description The firewall (fw4): zones, forwardings, rules, port forwards, NAT, IP sets and includes.
section defaults  Global settings.
  input                     Policy for input: ACCEPT, REJECT or DROP.
  output
  forward
  syn_flood       bool
  synflood_protect bool
  synflood_rate
  synflood_burst
  drop_invalid    bool
  flow_offloading bool
  flow_offloading_hw bool
  tcp_syncookies  bool
  tcp_ecn
  tcp_window_scaling bool
  accept_redirects bool
  accept_source_route bool
  custom_chains   bool
  disable_ipv6    bool
  auto_helper     bool
  auto_includes   bool
section zone  Zones.
  name                      Zone name, used by forwardings and rules.
  network         list      Logical interfaces in the zone.
  device          list      Network devices in the zone.
  subnet          list
  input
  output
  forward
  masq            bool
  masq6           bool
  masq_src        list
  masq_dest       list
  mtu_fix         bool
  family
  conntrack       bool
  log             uint8
  log_limit
  extra_src
  extra_dest
  helper          list
  auto_helper     bool
section forwarding  Forwardings between zones.
  name
  src
  dest
  family
  enabled         bool
section rule  Traffic rules.
  name
  enabled         bool
  family
  src
  src_ip          list
  src_mac         list
  src_port
  dest
  dest_ip         list
  dest_port
  proto           list
  icmp_type       list
  target
  limit
  limit_burst
  mark
  set_mark
  set_xmark
  dscp
  set_dscp
  helper
  set_helper
  ipset
  device
  direction
  log             bool
  counter         bool
  start_date
  stop_date
  start_time
  stop_time
  weekdays
  monthdays
  utc_time        bool
  extra
section redirect  Port forwards (DNAT) and SNAT redirects.
  name
  enabled         bool
  family
  src
  src_ip
  src_dip
  src_mac
  src_port
  src_dport
  proto           list
  dest
  dest_ip
  dest_port
  target
  reflection      bool
  reflection_src
  reflection_zone list
  ipset
  helper
  mark
  limit
  limit_burst
  log             bool
  counter         bool
  extra
section nat  NAT rules.
  name
  enabled         bool
  family
  src
  src_ip
  src_port
  dest_ip
  dest_port
  proto           list
  device
  target
  snat_ip
  snat_port
  mark
  log             bool
  counter         bool
  extra
section ipset  IP sets.
  name
  enabled         bool
  family
  match           list
  entry           list
  loadfile
  maxelem         uint32
  timeout         uint32
  counters        bool
  comment
section include  Includes of nftables snippets or scripts.
  enabled         bool
  path
  type
  position
  chain
  fw4_compatible  bool
