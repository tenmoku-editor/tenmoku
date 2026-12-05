// Deployment manifests for a small web service.
# Hash comments are Jsonnet too.
/* A block comment,
   over two lines. */

local lib = import 'lib/k8s.libsonnet';
local banner = importstr "assets/banner.txt";

local replicas = 3, region = 'eu-west-1';

local port(name, number=8080, protocol='TCP') = {
  name: name,
  containerPort: number,
  protocol: protocol,
};

local scale = function(count, factor=2) count * factor;

local envs = ['dev', 'staging', 'prod'];
local doubled = [x * 2 for x in [1, 2, 3] if x > 1];
local byName = { [env + '-config']: { env: env } for env in envs if env != 'dev' };

local base = {
  apiVersion: 'apps/v1',
  kind: 'Deployment',
  labels:: { app: 'web', tier: 'frontend' },
  internal::: true,
  replicas: 1,
  ready: false,
  owner: null,
  limits: { cpu: 0.5, memory: 512, mask: 0xff, burst: 1.5e3 },
  describe(prefix):: '%s: %s' % [prefix, self.kind],
};

{
  local this = self,

  assert this.replicas > 0 : 'replicas must be positive',

  deployment: base + {
    replicas: scale(replicas),
    labels+: { region: region },
    summary: super.describe('kind'),
    kindAgain: super['kind'],
    root: $.name,
    ports: [
      port('http'),
      port('metrics', number=9090),
    ],
  },

  name: "web-service",
  'quoted-field': this.name,
  ["computed-" + region]: true,
  [region]: lib.zone(region) tailstrict,

  hostPath: @'C:\data\web',
  quoted: @"a verbatim \n stays",
  escaped: 'tab\there, quote \' there',

  script: |||
    #!/bin/sh
    echo "starting %(name)s"
    exec serve || exit 1
  ||| % { name: this.name },

  upper: std.map(function(e) std.asciiUpper(e), envs),
  message: std.format('%d replicas in %s', [replicas, region]),
  keys: std.objectFields(byName),
  first: envs[0],
  tail: envs[1:],
  tier: base.labels.tier,
  version: base['apiVersion'],
  inherited: 'kind' in base,
  size: if replicas >= 3 && !base.ready then 'large' else 'small',
  checked: if std.length(banner) == 0 then error 'empty banner' else banner,
  merged: base { replicas: -1 },
  total: std.foldl(function(a, b) a + b, doubled, 0),
  configs: byName,
}
