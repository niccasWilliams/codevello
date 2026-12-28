# The parameter is called `gateway_timeout` here, while README.md still documents the old
# name `legacy_gateway_timeout`.

module "api_gateway" {
  source          = "./modules/gateway"
  gateway_timeout = 30
  enable_tls      = true
}
