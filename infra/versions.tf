terraform {
  # The version CI checks with, see the job `checks` in .github/workflows/ci.yml.
  required_version = "~> 1.13.12"

  required_providers {
    hcloud = {
      source  = "hetznercloud/hcloud"
      version = "1.72.0"
    }
  }

  # No backend: where the state lives is open, see README.md.
}

# The provider reads its API token from HCLOUD_TOKEN. No variable holds it.
provider "hcloud" {}
