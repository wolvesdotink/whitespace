resource "hcloud_network" "main" {
  name     = "${var.name_prefix}-private"
  ip_range = var.network_ip_range
}

# Type `cloud`: the API changelog deprecates type `server` (15 October 2026).
resource "hcloud_network_subnet" "main" {
  network_id   = hcloud_network.main.id
  type         = "cloud"
  network_zone = "eu-central"
  ip_range     = cidrsubnet(var.network_ip_range, 8, 1)
}
