// Deployment configuration schema.
package deploy

import (
	"strings"
	"list"
)

// A definition describes the shape of a service.
#Schema: {
	name!:    string
	replicas: *1 | int
	port:     >=1024 & <=65535
	env:      "dev" | "staging" | "prod"
	owner?:   string
	tags:     [...string]
	limits: {
		cpu:    >=0 & <=10
		memory: =~"^[0-9]+Mi$"
	}
	nested: [string]: int
	flag:   bool | *false
	ratio:  float | *0.5
	big:    1Ki
	empty:  null
	hex:    0xFF
	any:    _
}

services: [Name=string]: #Schema & {
	name: Name
	@go(Name)
}

services: web: {
	name:     "web"
	replicas: 3
	port:     8080
	env:      "prod"
	tags: ["frontend", "public"]
	limits: cpu: 2
}

services: api: {
	port:  9090
	env:   "dev"
	owner: "team-a"
}

names: [for k, v in services {k}]
count: len(names)
upper: strings.ToUpper("web")
joined: strings.Join(names, ",")
total: list.Sum([1, 2, 3])

ports: {
	for k, v in services if v.env != "dev" {
		"\(k)": v.port
	}
}

let prefix = "svc"

if count > 1 {
	summary: "\(prefix): \(count) services"
}

message: """
	Deploying \(count) services
	to the "prod" cluster.
	"""

escaped: "tab\there \u00e9\n"

#Alias: #Schema
_hidden:  true
