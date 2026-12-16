package lldpd
description The LLDP daemon lldpd.
section lldpd  lldpd settings.
  enabled         bool
  enable_lldp     bool
  force_lldp      bool
  enable_cdp      bool
  cdp_version
  force_cdp       bool
  enable_fdp      bool
  force_fdp       bool
  enable_sonmp    bool
  force_sonmp     bool
  enable_edp      bool
  force_edp       bool
  interface       list      Interfaces to run LLDP on.
  cid_interface   list      Interfaces the chassis ID is taken from.
  lldp_hostname             System name to announce.
  lldp_description          System description to announce.
  lldp_platform
  lldp_location
  lldp_class      uint8
  lldp_policy
  lldp_agenttype
  lldp_portidsubtype
  lldp_tx_interval uint32
  lldp_tx_hold    uint32
  lldp_mgmt_ip
  lldp_mgmt_addr_advertisements bool
  lldp_capability_advertisements bool
  lldp_syscapabilities list
  lldp_no_version bool
  lldpmed_no_inventory bool
  lldpmed_fast_start bool
  lldpmed_fast_start_tx_interval uint32
  agentxsocket
  readonly_mode   bool
  filter          uint8
