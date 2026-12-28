# Gateway deployment (sample)

A tiny workspace for trying the agent: this guide still uses a parameter name that `main.tf`
has since renamed. Ask the agent to find and fix the mismatch.

```hcl
module "api_gateway" {
  source                 = "./modules/gateway"
  legacy_gateway_timeout = 30
}
```
