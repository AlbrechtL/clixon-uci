package dhcp
description DNS and DHCP: dnsmasq, odhcpd, pools, static leases and DNS records.
section dnsmasq  dnsmasq instances.
  domainneeded    bool
  boguspriv       bool
  filterwin2k     bool
  localise_queries bool
  rebind_protection bool
  rebind_localhost bool
  rebind_domain   list
  local
  domain
  expandhosts     bool
  nonegcache      bool
  cachesize       uint32
  authoritative   bool
  readethers      bool
  leasefile
  resolvfile
  noresolv        bool
  nonwildcard     bool
  localservice    bool
  ednspacket_max  uint16
  filter_aaaa     bool
  filter_a        bool
  sequential_ip   bool
  logqueries      bool
  port            uint16
  server          list
  address         list
  interface       list
  notinterface    list
  listen_address  list
  confdir
  dhcp_boot
section dhcp  DHCP and router advertisement settings per interface.
  interface                 Logical interface.
  ignore          bool      Whether to serve no DHCP here.
  start           uint32    First address, as offset in the subnet.
  limit           uint32    Number of addresses.
  leasetime                 e.g. 12h.
  dynamicdhcp     bool
  force           bool
  netmask
  dhcpv4
  dhcpv6
  ra
  ra_flags        list
  ra_slaac        bool
  ra_management
  ra_default
  ndp
  master          bool
  dns             list
  dhcp_option     list
  dhcp_option_force list
  tag             list
  networkid
section odhcpd  odhcpd settings.
  maindhcp        bool
  leasefile
  leasetrigger
  loglevel        uint8
  piofolder
  piodir          Directory of the prefix information option state.
  hostsdir        Directory of the hosts files for dnsmasq.
  leasedir        Directory of the lease state.
section host  Static leases.
  name
  mac             list
  ip
  leasetime
  duid
  hostid
  tag
  dns             bool
  broadcast       bool
section domain  Host name to address records.
  name
  ip
section cname  CNAME records.
  cname
  target
section srvhost  SRV records.
  srv
  target
  port            uint16
  class           uint16
  weight          uint16
section mxhost  MX records.
  domain
  relay
  pref            uint16
section boot  Network boot.
  filename
  servername
  serveraddress
  networkid
  dhcp_option     list
  force           bool
section mac  Tags by MAC address.
  mac
  networkid
  dhcp_option     list
section tag  DHCP options by tag.
  dhcp_option     list
  force           bool
section relay  DHCP relays.
  local_addr
  server_addr
  interface
section ipset  dnsmasq IP sets.
  name            list
  domain          list
  table
  table_family
