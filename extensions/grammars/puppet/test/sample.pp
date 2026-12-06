# @summary A web server profile, with its defaults from Hiera.
#
# @param port The port to listen on.
/*
 * Managed by Puppet: local changes are overwritten.
 */
class profile::web (
  String $port = '80',
  Optional[Integer] $workers = undef,
  Array[String] $aliases = ['www', 'web'],
  Hash[String, Integer] $limits = { 'nofile' => 1024 },
) inherits profile::base {
  include profile::firewall
  require profile::users
  contain(profile::nginx)

  $family = $facts['os']['family']
  $docroot = lookup('profile::web::docroot', String, 'first', '/var/www')
  $ratio = 0.75

  $aliases.each |$item| {
    file { "/etc/nginx/sites-enabled/${item}.conf":
      ensure  => file,
      content => "server_name ${item}.example.com; # ${port}\n",
      mode    => '0644',
    }
  }

  if $family == 'RedHat' {
    $package = 'nginx'
  } elsif $family =~ /^Debian/ {
    $package = 'nginx-full'
  } else {
    fail("Unsupported family: ${family}")
  }

  unless $workers {
    notice('Using the default worker count')
  }

  case $family {
    'RedHat', 'Fedora': {
      $service = 'nginx'
    }
    default: {
      $service = 'nginx'
    }
  }

  $user = $family ? {
    'RedHat' => 'nginx',
    default  => 'www-data',
  }

  File {
    owner => 'root',
    group => 'root',
  }

  package { $package:
    ensure => installed,
  }

  service { 'nginx':
    ensure    => running,
    enable    => true,
    subscribe => File['/etc/nginx/nginx.conf'],
  }

  @user { 'deploy':
    ensure => present,
    groups => ['admin'],
  }

  Package['nginx'] -> Service['nginx']
  File['/etc/nginx/nginx.conf'] ~> Service['nginx']
  User <| groups == 'admin' |>
}

define profile::vhost (
  String $docroot,
  Integer $priority = 10,
  Boolean $ssl = false,
) {
  $names = [$title, "www.${title}"]

  file { "/etc/nginx/conf.d/${priority}-${title}.conf":
    ensure  => file,
    content => template('profile/vhost.conf.erb'),
    require => Package['nginx'],
  }
}

function profile::port_for(String $name) >> Integer {
  $name ? {
    'https' => 443,
    default => 80,
  }
}

node 'web01.example.com' {
  include profile::web

  profile::vhost { 'example.com':
    docroot => '/var/www/example',
    ssl     => true,
  }
}

node 'db01.example.com', 'db02.example.com' {
  include profile::database
}

node default {
  notify { 'Unclassified node': }
}
