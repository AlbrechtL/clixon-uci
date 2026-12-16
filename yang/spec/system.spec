package system
description System settings: host name, time zone, logging, NTP and LEDs.
section system  Host name, time zone and logging.
  hostname                  Host name.
  description               Free text, shown in LuCI.
  notes                     Free text.
  timezone                  POSIX TZ string, e.g. CET-1CEST,M3.5.0,M10.5.0/3.
  zonename                  Time zone name, e.g. Europe/Berlin.
  log_size       uint32     Size of the log buffer in KiB.
  log_buffer_size uint32    Size of the kernel log buffer in KiB.
  log_ip                    Remote syslog server.
  log_port       uint16     Remote syslog port.
  log_proto                 Remote syslog protocol: udp or tcp.
  log_file                  File to log to instead of the ring buffer.
  log_remote     bool       Whether to log to the remote server.
  log_hostname              Host name sent to the remote server.
  conloglevel    uint8      Console log level.
  cronloglevel   uint8      cron's log level.
  klogconloglevel uint8     Kernel console log level.
  urandom_seed              Seed file for urandom.
  ttylogin       bool       Whether a password is asked on the serial console.
  compat_version            Configuration compatibility version.
section timeserver  NTP client and server.
  enabled        bool       Whether the NTP client runs.
  enable_server  bool       Whether the switch serves NTP.
  interface                 Interface to serve NTP on.
  server         list       NTP servers.
  use_dhcp       bool       Whether to use NTP servers from DHCP.
section led  LED triggers.
  name                      Description.
  sysfs                     LED in /sys/class/leds.
  trigger                   Kernel trigger, e.g. netdev, timer, none.
  default        bool       State at boot.
  dev                       Network device for the netdev trigger.
  mode                      netdev modes, e.g. link tx rx.
  delayon        uint32     timer trigger: on time in ms.
  delayoff       uint32     timer trigger: off time in ms.
  interval       uint32     Interval in ms.
