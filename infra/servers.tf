resource "hcloud_ssh_key" "admin" {
  count      = length(var.ssh_public_keys)
  name       = "${var.name_prefix}-admin-${count.index + 1}"
  public_key = var.ssh_public_keys[count.index]
}

locals {
  pools = {
    hub      = var.hub
    worker   = var.worker
    reviewer = var.reviewer
  }

  # One entry per server, keyed "hub-1", "hub-2", ... Shrinking a pool
  # removes its highest numbers first. Pool servers hold no data.
  pool_servers = merge([
    for role, pool in local.pools : {
      for i in range(pool.size) : "${role}-${i + 1}" => merge(pool, { role = role })
    }
  ]...)
}

resource "hcloud_server" "pool" {
  for_each    = local.pool_servers
  name        = "${var.name_prefix}-${each.key}"
  server_type = each.value.server_type
  image       = each.value.image
  location    = each.value.location
  ssh_keys    = hcloud_ssh_key.admin[*].id

  labels = {
    service = var.name_prefix
    role    = each.value.role
  }

  network {
    network_id = hcloud_network.main.id
    subnet_id  = hcloud_network_subnet.main.id
    # The provider's documentation: without this, OpenTofu detaches and
    # attaches the network on every apply.
    alias_ips = []
  }

  # The provider's documentation: the subnet must exist before the server.
  # The firewalls too, so that each role's firewall exists before its
  # servers. It reaches them by their labels.
  depends_on = [hcloud_network_subnet.main, hcloud_firewall.role]
}

# The database server and its volume hold the platform's data. The guard
# against OpenTofu is prevent_destroy: it refuses any plan that destroys
# them, for as long as these blocks stand. Hetzner's delete protection is
# the second guard, against a deletion by other means; README.md says what
# the provider does with it.
resource "hcloud_server" "database" {
  name               = "${var.name_prefix}-database"
  server_type        = var.database.server_type
  image              = var.database.image
  location           = var.database.location
  ssh_keys           = hcloud_ssh_key.admin[*].id
  delete_protection  = true
  rebuild_protection = true

  labels = {
    service = var.name_prefix
    role    = "database"
  }

  network {
    network_id = hcloud_network.main.id
    subnet_id  = hcloud_network_subnet.main.id
    alias_ips  = []
  }

  depends_on = [hcloud_network_subnet.main, hcloud_firewall.role]

  lifecycle {
    prevent_destroy = true
    # A new key or a newer image would replace the server. Both stay what
    # they were at creation; a rebuild is a deliberate, reviewed change.
    ignore_changes = [ssh_keys, image]
  }
}

resource "hcloud_volume" "database" {
  name              = "${var.name_prefix}-database-data"
  size              = var.database.volume_size_gb
  location          = var.database.location
  delete_protection = true

  labels = {
    service = var.name_prefix
    role    = "database"
  }

  lifecycle {
    prevent_destroy = true
  }
}

# A separate attachment, so the volume outlives its server.
resource "hcloud_volume_attachment" "database" {
  volume_id = hcloud_volume.database.id
  server_id = hcloud_server.database.id
}
