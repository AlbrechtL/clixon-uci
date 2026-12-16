package rstp
description Spanning tree of bridges (mstpd), as configured by luci-app-rstp.
section bridge  Spanning tree of a bridge.
  name                      The bridge, e.g. br-lan.
  enabled         bool
  mode                      stp, rstp or mstp.
  priority        uint32
  max_age         uint8
  forward_delay   uint8
  hello_time      uint8
  hold_count      uint8
  max_hops        uint8
  ageing_time     uint32
section port  Spanning tree settings of a bridge port.
  bridge
  port
  admin_edge_port bool
  auto_edge_port  bool
