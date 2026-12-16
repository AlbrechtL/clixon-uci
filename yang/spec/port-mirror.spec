package port-mirror
description Port mirroring with tc.
section mirror  A mirror session.
  enabled         bool
  source                    Port whose traffic is mirrored.
  target                    Port the copy goes to.
  ingress         bool      Mirror received traffic.
  egress          bool      Mirror sent traffic.
