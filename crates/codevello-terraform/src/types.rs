//! What the types of resources are: their names for people, what they are for, and which of them
//! hold data that is gone with them. Azure has names of its own here, all others get one made of
//! the type.

/// What a type of resource is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    /// `SQL database`.
    pub name: String,
    /// `Databases`.
    pub service: &'static str,
    /// The name of the provider as the type has it: `azurerm`.
    pub provider: String,
    /// What is gone when one is deleted: `its data`.
    pub loses: Option<&'static str>,
}

/// The one list of types that hold data. A name with a `/` is that of a type of Azure, as
/// `azapi_resource` names it, in lower case.
const HOLDS_DATA: &[(&str, &[&str])] = &[
    (
        "all databases on it",
        &[
            "azurerm_cosmosdb_account",
            "azurerm_mariadb_server",
            "azurerm_mssql_managed_instance",
            "azurerm_mssql_server",
            "azurerm_mysql_flexible_server",
            "azurerm_mysql_server",
            "azurerm_postgresql_flexible_server",
            "azurerm_postgresql_server",
            "azurerm_sql_managed_instance",
            "azurerm_sql_server",
            "aws_db_instance",
            "aws_docdb_cluster",
            "aws_neptune_cluster",
            "aws_rds_cluster",
            "aws_redshift_cluster",
            "google_alloydb_cluster",
            "google_bigtable_instance",
            "google_spanner_instance",
            "google_sql_database_instance",
            "microsoft.dbformysql/flexibleservers",
            "microsoft.dbforpostgresql/flexibleservers",
            "microsoft.documentdb/databaseaccounts",
            "microsoft.documentdb/mongoclusters",
            "microsoft.sql/managedinstances",
            "microsoft.sql/servers",
        ],
    ),
    (
        "its data",
        &[
            "azurerm_cosmosdb_cassandra_keyspace",
            "azurerm_cosmosdb_cassandra_table",
            "azurerm_cosmosdb_gremlin_database",
            "azurerm_cosmosdb_gremlin_graph",
            "azurerm_cosmosdb_mongo_collection",
            "azurerm_cosmosdb_mongo_database",
            "azurerm_cosmosdb_sql_container",
            "azurerm_cosmosdb_sql_database",
            "azurerm_cosmosdb_table",
            "azurerm_databricks_workspace",
            "azurerm_kusto_cluster",
            "azurerm_kusto_database",
            "azurerm_machine_learning_workspace",
            "azurerm_managed_redis",
            "azurerm_mariadb_database",
            "azurerm_mongo_cluster",
            "azurerm_mssql_database",
            "azurerm_mssql_managed_database",
            "azurerm_mysql_database",
            "azurerm_mysql_flexible_database",
            "azurerm_postgresql_database",
            "azurerm_postgresql_flexible_server_database",
            "azurerm_redis_cache",
            "azurerm_redis_enterprise_cluster",
            "azurerm_redis_enterprise_database",
            "azurerm_search_service",
            "azurerm_sql_database",
            "azurerm_synapse_sql_pool",
            "azurerm_synapse_workspace",
            "aws_dynamodb_table",
            "aws_elasticache_cluster",
            "aws_elasticache_replication_group",
            "aws_elasticsearch_domain",
            "aws_opensearch_domain",
            "google_bigquery_dataset",
            "google_bigquery_table",
            "google_bigtable_table",
            "google_firestore_database",
            "google_redis_instance",
            "google_spanner_database",
            "google_sql_database",
            "microsoft.cache/redis",
            "microsoft.cache/redisenterprise",
            "microsoft.dbformysql/flexibleservers/databases",
            "microsoft.dbforpostgresql/flexibleservers/databases",
            "microsoft.kusto/clusters",
            "microsoft.kusto/clusters/databases",
            "microsoft.search/searchservices",
            "microsoft.sql/managedinstances/databases",
            "microsoft.sql/servers/databases",
            "microsoft.synapse/workspaces",
        ],
    ),
    (
        "the files in it",
        &[
            "azurerm_netapp_volume",
            "azurerm_storage_account",
            "azurerm_storage_blob",
            "azurerm_storage_container",
            "azurerm_storage_data_lake_gen2_filesystem",
            "azurerm_storage_data_lake_gen2_path",
            "azurerm_storage_queue",
            "azurerm_storage_share",
            "azurerm_storage_share_directory",
            "azurerm_storage_share_file",
            "azurerm_storage_table",
            "aws_efs_file_system",
            "aws_fsx_lustre_file_system",
            "aws_fsx_ontap_file_system",
            "aws_fsx_openzfs_file_system",
            "aws_fsx_windows_file_system",
            "aws_s3_bucket",
            "aws_s3_directory_bucket",
            "aws_s3_object",
            "google_filestore_instance",
            "google_storage_bucket",
            "google_storage_bucket_object",
            "microsoft.netapp/netappaccounts/capacitypools/volumes",
            "microsoft.storage/storageaccounts",
            "microsoft.storage/storageaccounts/blobservices/containers",
            "microsoft.storage/storageaccounts/fileservices/shares",
        ],
    ),
    (
        "what is on it",
        &[
            "azurerm_managed_disk",
            "azurerm_snapshot",
            "aws_ebs_snapshot",
            "aws_ebs_volume",
            "google_compute_disk",
            "google_compute_region_disk",
            "google_compute_snapshot",
            "kubernetes_persistent_volume",
            "kubernetes_persistent_volume_claim",
            "kubernetes_persistent_volume_claim_v1",
            "kubernetes_persistent_volume_v1",
            "kubernetes_stateful_set",
            "kubernetes_stateful_set_v1",
            "microsoft.compute/disks",
            "microsoft.compute/snapshots",
        ],
    ),
    (
        "what is on its own disk",
        &[
            "azurerm_linux_virtual_machine",
            "azurerm_virtual_machine",
            "azurerm_windows_virtual_machine",
            "aws_instance",
            "google_compute_instance",
            "microsoft.compute/virtualmachines",
        ],
    ),
    (
        "the secrets and keys in it",
        &[
            "azurerm_app_configuration",
            "azurerm_key_vault",
            "azurerm_key_vault_managed_hardware_security_module",
            "microsoft.appconfiguration/configurationstores",
            "microsoft.keyvault/managedhsms",
            "microsoft.keyvault/vaults",
        ],
    ),
    (
        "its value, and access to whatever was encrypted with it",
        &[
            "azurerm_key_vault_certificate",
            "azurerm_key_vault_key",
            "azurerm_key_vault_secret",
            "aws_kms_key",
            "aws_secretsmanager_secret",
            "google_kms_crypto_key",
            "google_secret_manager_secret",
            "kubernetes_secret",
            "kubernetes_secret_v1",
            "microsoft.keyvault/vaults/keys",
            "microsoft.keyvault/vaults/secrets",
        ],
    ),
    (
        "the backups in it",
        &[
            "azurerm_backup_protected_file_share",
            "azurerm_backup_protected_vm",
            "azurerm_data_protection_backup_vault",
            "azurerm_recovery_services_vault",
            "aws_backup_vault",
            "aws_db_snapshot",
            "microsoft.dataprotection/backupvaults",
            "microsoft.recoveryservices/vaults",
        ],
    ),
    (
        "the images and packages in it",
        &[
            "azurerm_container_registry",
            "aws_ecr_repository",
            "google_artifact_registry_repository",
            "microsoft.containerregistry/registries",
        ],
    ),
    (
        "messages that were not read yet",
        &[
            "azurerm_eventhub",
            "azurerm_eventhub_namespace",
            "azurerm_servicebus_namespace",
            "azurerm_servicebus_queue",
            "azurerm_servicebus_subscription",
            "azurerm_servicebus_topic",
            "aws_kinesis_stream",
            "aws_msk_cluster",
            "aws_sqs_queue",
            "google_pubsub_subscription",
            "google_pubsub_topic",
            "microsoft.eventhub/namespaces",
            "microsoft.eventhub/namespaces/eventhubs",
            "microsoft.servicebus/namespaces",
            "microsoft.servicebus/namespaces/queues",
            "microsoft.servicebus/namespaces/topics",
        ],
    ),
    (
        "the logs in it",
        &[
            "azurerm_application_insights",
            "azurerm_log_analytics_workspace",
            "aws_cloudwatch_log_group",
            "google_logging_project_bucket_config",
            "microsoft.operationalinsights/workspaces",
        ],
    ),
    (
        "everything in it",
        &[
            "azurerm_kubernetes_cluster",
            "azurerm_resource_group",
            "azurerm_subscription",
            "aws_eks_cluster",
            "google_container_cluster",
            "google_project",
            "kubernetes_namespace",
            "kubernetes_namespace_v1",
            "microsoft.containerservice/managedclusters",
            "microsoft.resources/resourcegroups",
        ],
    ),
];

/// What a resource is for, by what its type has in it. The first that fits counts, so a rule for
/// a database stands before `server` or `network` could claim its firewall.
const SERVICES: &[(&str, &[&str])] = &[
    ("Containers", &["_kubernetes_", "_helm_", "_kubectl_"]),
    (
        "Secrets and keys",
        &[
            "key_vault",
            "secret",
            "_kms_",
            "certificate",
            "_acm_",
            "_tls_",
        ],
    ),
    (
        "Databases",
        &[
            "sql",
            "mariadb",
            "cosmosdb",
            "document_db",
            "dynamodb",
            "_rds_",
            "_db_",
            "redis",
            "elasticache",
            "docdb",
            "neptune",
            "spanner",
            "firestore",
            "bigtable",
            "alloydb",
            "database",
            "mongo",
        ],
    ),
    (
        "Storage",
        &[
            "storage",
            "_s3_",
            "_efs_",
            "_fsx_",
            "_disk",
            "_ebs_",
            "netapp",
            "recovery_services",
            "backup",
            "data_protection",
            "data_lake",
            "filestore",
            "glacier",
            "snapshot",
        ],
    ),
    (
        "Messaging",
        &[
            "servicebus",
            "service_bus",
            "eventhub",
            "event_hub",
            "eventgrid",
            "event_grid",
            "_sqs_",
            "_sns_",
            "pubsub",
            "kinesis",
            "_mq_",
            "_msk_",
            "notification_hub",
        ],
    ),
    (
        "Monitoring",
        &[
            "monitor",
            "log_analytics",
            "operational_insights",
            "application_insights",
            "cloudwatch",
            "logging",
            "dashboard",
            "diagnostic",
            "alert",
            "grafana",
        ],
    ),
    (
        "Data and AI",
        &[
            "kusto",
            "synapse",
            "databricks",
            "data_factory",
            "bigquery",
            "redshift",
            "_glue_",
            "athena",
            "purview",
            "machine_learning",
            "cognitive",
            "_search_",
            "_fabric_",
            "opensearch",
            "elasticsearch",
            "bedrock",
            "vertex_ai",
            "sagemaker",
        ],
    ),
    (
        "Containers",
        &[
            "container",
            "_eks_",
            "_ecs_",
            "_ecr_",
            "cloud_run",
            "artifact_registry",
        ],
    ),
    (
        "Web and functions",
        &[
            "_web_app_",
            "function_app",
            "app_service",
            "service_plan",
            "static_web",
            "static_site",
            "lambda",
            "logic_app",
            "api_management",
            "app_configuration",
            "api_gateway",
            "apigateway",
            "cloudfunctions",
            "microsoft_web_",
        ],
    ),
    (
        "Network",
        &[
            "network",
            "subnet",
            "_vnet_",
            "_vpc",
            "_dns_",
            "_ip_",
            "_ips_",
            "_eip",
            "_route",
            "gateway",
            "firewall",
            "_lb",
            "_alb_",
            "_elb_",
            "load_balancer",
            "frontdoor",
            "front_door",
            "private_endpoint",
            "private_link",
            "_cdn_",
            "cloudfront",
            "traffic_manager",
            "bastion",
            "peering",
            "security_group",
            "_vpn_",
            "express_route",
        ],
    ),
    (
        "Identity and access",
        &[
            "_azuread_",
            "_role_",
            "_policy_",
            "_identity_",
            "_iam_",
            "service_account",
            "cognito",
            "_access_",
        ],
    ),
    (
        "Compute",
        &[
            "virtual_machine",
            "_vm_",
            "_instance_",
            "autoscal",
            "launch_template",
            "_batch_",
            "_ami_",
            "compute",
            "scale_set",
        ],
    ),
    (
        "Management",
        &[
            "resource_group",
            "management",
            "_lock_",
            "subscription",
            "project",
            "budget",
            "automation",
            "_time_",
            "_random_",
            "_null_",
            "terraform_data",
        ],
    ),
];

/// Names that the type alone would not give.
const NAMES: &[(&str, &str)] = &[
    ("azuread_application", "App registration"),
    ("azuread_service_principal", "Enterprise application"),
    ("azurerm_app_configuration", "App Configuration"),
    ("azurerm_application_insights", "Application Insights"),
    ("azurerm_cdn_frontdoor_profile", "Front Door"),
    ("azurerm_container_app", "Container app"),
    (
        "azurerm_container_app_environment",
        "Container Apps environment",
    ),
    ("azurerm_cosmosdb_account", "Cosmos DB account"),
    ("azurerm_cosmosdb_sql_container", "Cosmos DB container"),
    ("azurerm_cosmosdb_sql_database", "Cosmos DB database"),
    ("azurerm_eventhub", "Event hub"),
    ("azurerm_eventhub_namespace", "Event Hubs namespace"),
    ("azurerm_key_vault", "Key vault"),
    ("azurerm_kubernetes_cluster", "Kubernetes cluster (AKS)"),
    ("azurerm_kubernetes_cluster_node_pool", "Node pool (AKS)"),
    ("azurerm_lb", "Load balancer"),
    ("azurerm_linux_function_app", "Function app (Linux)"),
    ("azurerm_linux_virtual_machine", "Virtual machine (Linux)"),
    ("azurerm_linux_web_app", "Web app (Linux)"),
    ("azurerm_log_analytics_workspace", "Log Analytics workspace"),
    ("azurerm_monitor_diagnostic_setting", "Diagnostic setting"),
    ("azurerm_mssql_database", "SQL database"),
    ("azurerm_mssql_firewall_rule", "SQL firewall rule"),
    ("azurerm_mssql_server", "SQL server"),
    ("azurerm_mysql_flexible_server", "MySQL server"),
    ("azurerm_postgresql_flexible_server", "PostgreSQL server"),
    (
        "azurerm_postgresql_flexible_server_database",
        "PostgreSQL database",
    ),
    ("azurerm_redis_cache", "Redis cache"),
    ("azurerm_service_plan", "App Service plan"),
    ("azurerm_servicebus_namespace", "Service Bus namespace"),
    ("azurerm_servicebus_queue", "Service Bus queue"),
    ("azurerm_servicebus_topic", "Service Bus topic"),
    ("azurerm_static_web_app", "Static web app"),
    ("azurerm_storage_container", "Blob container"),
    ("azurerm_storage_share", "File share"),
    ("azurerm_user_assigned_identity", "Managed identity"),
    ("azurerm_windows_function_app", "Function app (Windows)"),
    (
        "azurerm_windows_virtual_machine",
        "Virtual machine (Windows)",
    ),
    ("azurerm_windows_web_app", "Web app (Windows)"),
    ("microsoft.app/containerapps", "Container app"),
    (
        "microsoft.app/managedenvironments",
        "Container Apps environment",
    ),
    (
        "microsoft.dbforpostgresql/flexibleservers",
        "PostgreSQL server",
    ),
    ("microsoft.documentdb/databaseaccounts", "Cosmos DB account"),
    ("microsoft.keyvault/vaults", "Key vault"),
    ("microsoft.sql/servers", "SQL server"),
    ("microsoft.sql/servers/databases", "SQL database"),
    ("microsoft.web/serverfarms", "App Service plan"),
    ("microsoft.web/sites", "Web app"),
];

/// Words that are written in capitals, or in a way of their own.
const WORDS: &[(&str, &str)] = &[
    ("acl", "ACL"),
    ("api", "API"),
    ("cdn", "CDN"),
    ("db", "DB"),
    ("dns", "DNS"),
    ("dynamodb", "DynamoDB"),
    ("ebs", "EBS"),
    ("ec2", "EC2"),
    ("ecr", "ECR"),
    ("ecs", "ECS"),
    ("efs", "EFS"),
    ("eip", "elastic IP"),
    ("eks", "EKS"),
    ("iam", "IAM"),
    ("ip", "IP"),
    ("kms", "KMS"),
    ("lb", "load balancer"),
    ("mssql", "SQL"),
    ("nat", "NAT"),
    ("postgresql", "PostgreSQL"),
    ("mysql", "MySQL"),
    ("rds", "RDS"),
    ("s3", "S3"),
    ("sns", "SNS"),
    ("sql", "SQL"),
    ("sqs", "SQS"),
    ("ssh", "SSH"),
    ("tls", "TLS"),
    ("vm", "VM"),
    ("vpc", "VPC"),
    ("vpn", "VPN"),
];

/// The provider of a type: `azurerm` of `azurerm_subnet`.
pub fn provider_of(kind: &str) -> &str {
    kind.split('_').next().unwrap_or(kind)
}

/// `Microsoft.App/containerApps` of `Microsoft.App/containerApps@2024-03-01`, as `azapi_resource`
/// names what it makes.
pub fn azure_type(written: &str) -> Option<&str> {
    let name = written.split('@').next()?;
    let is_plain = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "./-".contains(c));
    (is_plain && name.contains('.') && name.contains('/')).then_some(name)
}

/// `containerApps` and `container_apps` as `container_apps`.
fn snake(text: &str) -> String {
    let mut snake = String::with_capacity(text.len() + 8);
    let mut was_lower = false;
    for c in text.chars() {
        if c.is_uppercase() && was_lower {
            snake.push('_');
        }
        was_lower = c.is_lowercase() || c.is_ascii_digit();
        if c.is_alphanumeric() {
            snake.extend(c.to_lowercase());
        } else {
            snake.push('_');
        }
    }
    snake
}

fn words(snake: &str) -> String {
    let mut name = String::new();
    for word in snake.split('_').filter(|word| !word.is_empty()) {
        let known = WORDS.iter().find(|(plain, _)| *plain == word);
        let word = known.map_or(word, |(_, shown)| shown);
        if name.is_empty() {
            let mut chars = word.chars();
            name.extend(chars.next().map(|c| c.to_ascii_uppercase()));
            name.push_str(chars.as_str());
        } else {
            name.push(' ');
            name.push_str(word);
        }
    }
    name
}

/// What the resources of a type are. `azure` is the type behind an `azapi_resource`.
pub fn about(kind: &str, azure: Option<&str>) -> About {
    let provider = provider_of(kind);
    let lower = azure.map(str::to_ascii_lowercase);
    let key = lower.as_deref().unwrap_or(kind);
    let spelled = format!("_{}_", snake(azure.unwrap_or(kind)));
    let service = SERVICES
        .iter()
        .find(|(_, parts)| parts.iter().any(|part| spelled.contains(part)));
    let known = NAMES.iter().find(|(name, _)| *name == key);
    let name = known.map_or_else(
        || {
            // Of a type of Azure the last part says what it is.
            let own = azure.and_then(|name| name.rsplit('/').next()).map(snake);
            let bare = kind.strip_prefix(provider).unwrap_or(kind).to_owned();
            words(&own.unwrap_or(if bare.is_empty() {
                kind.to_owned()
            } else {
                bare
            }))
        },
        |(_, name)| (*name).to_owned(),
    );
    let holds = HOLDS_DATA.iter().find(|(_, types)| types.contains(&key));
    About {
        name,
        service: service.map_or("Other", |(service, _)| service),
        provider: provider.to_owned(),
        loses: holds.map(|(what, _)| *what),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_have_names_and_services_people_know() {
        for (kind, name, service) in [
            ("azurerm_mssql_database", "SQL database", "Databases"),
            (
                "azurerm_mssql_firewall_rule",
                "SQL firewall rule",
                "Databases",
            ),
            ("azurerm_storage_container", "Blob container", "Storage"),
            ("azurerm_subnet", "Subnet", "Network"),
            ("azurerm_public_ip", "Public IP", "Network"),
            (
                "azurerm_role_assignment",
                "Role assignment",
                "Identity and access",
            ),
            ("azurerm_resource_group", "Resource group", "Management"),
            (
                "azurerm_container_registry",
                "Container registry",
                "Containers",
            ),
            (
                "azurerm_web_application_firewall_policy",
                "Web application firewall policy",
                "Network",
            ),
            ("azuread_group", "Group", "Identity and access"),
            ("aws_s3_bucket_policy", "S3 bucket policy", "Storage"),
            ("aws_vpc", "VPC", "Network"),
            ("aws_instance", "Instance", "Compute"),
            ("google_compute_network", "Compute network", "Network"),
            ("kubernetes_secret_v1", "Secret v1", "Containers"),
            ("acme", "Acme", "Other"),
            ("", "", "Other"),
        ] {
            let about = about(kind, None);
            assert_eq!(
                (about.name.as_str(), about.service),
                (name, service),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_type_of_azure_is_known_through_azapi() {
        let azure = azure_type("Microsoft.App/containerApps@2024-03-01");
        let app = about("azapi_resource", azure);
        assert_eq!(
            (app.name.as_str(), app.service, app.provider.as_str()),
            ("Container app", "Containers", "azapi")
        );
        let pool = about("azapi_resource", Some("Microsoft.Sql/servers/elasticPools"));
        assert_eq!(
            (pool.name.as_str(), pool.service, pool.loses),
            ("Elastic pools", "Databases", None)
        );
        let vault = about("azapi_resource", Some("Microsoft.KeyVault/vaults"));
        assert!(vault.loses.is_some());
        assert_eq!(azure_type("var.type"), None);
    }

    #[test]
    fn the_list_of_what_holds_data_has_no_type_twice() {
        let mut all: Vec<&str> = HOLDS_DATA
            .iter()
            .flat_map(|(_, one)| *one)
            .copied()
            .collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
        assert!(all.iter().all(|one| *one == one.to_ascii_lowercase()));
        assert!(about("azurerm_subnet", None).loses.is_none());
    }
}
