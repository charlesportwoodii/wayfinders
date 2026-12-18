/// Every metric family wayfinder exposes. Names, help text and types live only here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Metric {
    DnsQueriesTotal,
    DnsQueryDurationSeconds,
    DnsZoneQueriesTotal,
    DnsDroppedTotal,
    DnsStreamConnections,
    DnsTruncatedTotal,
    CacheLookupsTotal,
    CacheEntries,
    UpstreamAttemptsTotal,
    UpstreamDurationSeconds,
    UpstreamHealthy,
    ZoneRecords,
    Overrides,
    ConsulUp,
    SyncAppliedIndex,
    SyncLastSuccessTimestampSeconds,
    SyncHeldTotal,
    TlsCertExpiryTimestampSeconds,
    ApiRequestsTotal,
    ProcessResidentMemoryBytes,
    ProcessCpuSecondsTotal,
    ProcessStartTimeSeconds,
    BuildInfo,
    NodeLastSeenTimestampSeconds,
}

impl Metric {
    pub const PREFIX: &'static str = "wayfinder_";

    pub const ALL: [Metric; 24] = [
        Metric::DnsQueriesTotal,
        Metric::DnsQueryDurationSeconds,
        Metric::DnsZoneQueriesTotal,
        Metric::DnsDroppedTotal,
        Metric::DnsStreamConnections,
        Metric::DnsTruncatedTotal,
        Metric::CacheLookupsTotal,
        Metric::CacheEntries,
        Metric::UpstreamAttemptsTotal,
        Metric::UpstreamDurationSeconds,
        Metric::UpstreamHealthy,
        Metric::ZoneRecords,
        Metric::Overrides,
        Metric::ConsulUp,
        Metric::SyncAppliedIndex,
        Metric::SyncLastSuccessTimestampSeconds,
        Metric::SyncHeldTotal,
        Metric::TlsCertExpiryTimestampSeconds,
        Metric::ApiRequestsTotal,
        Metric::ProcessResidentMemoryBytes,
        Metric::ProcessCpuSecondsTotal,
        Metric::ProcessStartTimeSeconds,
        Metric::BuildInfo,
        Metric::NodeLastSeenTimestampSeconds,
    ];

    /// The name without the `wayfinder_` prefix.
    pub fn short(self) -> &'static str {
        match self {
            Metric::DnsQueriesTotal => "dns_queries_total",
            Metric::DnsQueryDurationSeconds => "dns_query_duration_seconds",
            Metric::DnsZoneQueriesTotal => "dns_zone_queries_total",
            Metric::DnsDroppedTotal => "dns_dropped_total",
            Metric::DnsStreamConnections => "dns_stream_connections",
            Metric::DnsTruncatedTotal => "dns_truncated_total",
            Metric::CacheLookupsTotal => "cache_lookups_total",
            Metric::CacheEntries => "cache_entries",
            Metric::UpstreamAttemptsTotal => "upstream_attempts_total",
            Metric::UpstreamDurationSeconds => "upstream_duration_seconds",
            Metric::UpstreamHealthy => "upstream_healthy",
            Metric::ZoneRecords => "zone_records",
            Metric::Overrides => "overrides",
            Metric::ConsulUp => "consul_up",
            Metric::SyncAppliedIndex => "sync_applied_index",
            Metric::SyncLastSuccessTimestampSeconds => "sync_last_success_timestamp_seconds",
            Metric::SyncHeldTotal => "sync_held_total",
            Metric::TlsCertExpiryTimestampSeconds => "tls_cert_expiry_timestamp_seconds",
            Metric::ApiRequestsTotal => "api_requests_total",
            Metric::ProcessResidentMemoryBytes => "process_resident_memory_bytes",
            Metric::ProcessCpuSecondsTotal => "process_cpu_seconds_total",
            Metric::ProcessStartTimeSeconds => "process_start_time_seconds",
            Metric::BuildInfo => "build_info",
            Metric::NodeLastSeenTimestampSeconds => "node_last_seen_timestamp_seconds",
        }
    }

    pub fn name(self) -> String {
        format!("{}{}", Self::PREFIX, self.short())
    }

    /// The family with this short name.
    pub fn from_short(short: &str) -> Option<Metric> {
        Self::ALL.into_iter().find(|m| m.short() == short)
    }

    /// `counter`, `gauge` or `histogram`.
    pub fn kind(self) -> &'static str {
        match self {
            Metric::DnsQueryDurationSeconds | Metric::UpstreamDurationSeconds => "histogram",
            Metric::DnsQueriesTotal
            | Metric::DnsZoneQueriesTotal
            | Metric::DnsDroppedTotal
            | Metric::DnsTruncatedTotal
            | Metric::CacheLookupsTotal
            | Metric::UpstreamAttemptsTotal
            | Metric::SyncHeldTotal
            | Metric::ApiRequestsTotal
            | Metric::ProcessCpuSecondsTotal => "counter",
            _ => "gauge",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Metric::DnsQueriesTotal => {
                "DNS queries answered, by listener, resolution step and response code."
            }
            Metric::DnsQueryDurationSeconds => "Time to answer a DNS query.",
            Metric::DnsZoneQueriesTotal => "Answers from a local zone, by the zone that matched.",
            Metric::DnsDroppedTotal => "DNS queries or replies dropped, by reason.",
            Metric::DnsStreamConnections => "Open TCP and DoT client connections.",
            Metric::DnsTruncatedTotal => "UDP replies sent truncated.",
            Metric::CacheLookupsTotal => "Answer cache lookups: fresh, stale or miss.",
            Metric::CacheEntries => "Entries in the answer cache.",
            Metric::UpstreamAttemptsTotal => "Queries sent to an upstream, by result.",
            Metric::UpstreamDurationSeconds => "Time an upstream took to reply.",
            Metric::UpstreamHealthy => "1 when the health probe last reached the upstream.",
            Metric::ZoneRecords => "Records in a local zone.",
            Metric::Overrides => "Override names served.",
            Metric::ConsulUp => "1 when the last Consul request worked.",
            Metric::SyncAppliedIndex => "Consul index of the data this node serves.",
            Metric::SyncLastSuccessTimestampSeconds => {
                "Unix time of the last good sync with Consul."
            }
            Metric::SyncHeldTotal => "Changes from Consul held back, by reason.",
            Metric::TlsCertExpiryTimestampSeconds => {
                "Unix time when the served certificate expires."
            }
            Metric::ApiRequestsTotal => "REST API requests, by route and status.",
            Metric::ProcessResidentMemoryBytes => "Resident memory of the process.",
            Metric::ProcessCpuSecondsTotal => "CPU time used by the process.",
            Metric::ProcessStartTimeSeconds => "Unix time the process started.",
            Metric::BuildInfo => "Always 1; the version is a label.",
            Metric::NodeLastSeenTimestampSeconds => {
                "Unix time of a node's last heartbeat in Consul."
            }
        }
    }
}
