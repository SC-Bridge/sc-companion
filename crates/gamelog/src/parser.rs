use chrono::{DateTime, Utc};
use companion_core::{Event, Source};
use regex::{Captures, Regex, RegexSet};

type Extract = fn(&Captures) -> Vec<(&'static str, String)>;

struct Pattern {
    name: &'static str,
    /// The event type emitted. Internal steps of a two-line notification use
    /// their own names and never leave the parser.
    kind: &'static str,
    regex: &'static str,
    extract: Extract,
}

fn none(_: &Captures) -> Vec<(&'static str, String)> {
    Vec::new()
}

fn cap(c: &Captures, i: usize) -> String {
    c.get(i).map_or_else(String::new, |m| m.as_str().to_string())
}

fn trimmed(c: &Captures, i: usize) -> String {
    cap(c, i).trim().to_string()
}

/// Splits "Manufacturer Ship : Owner" into ship and owner.
fn ship_channel(channel: &str) -> (String, String) {
    let channel = channel.strip_prefix("@vehicle_Name").unwrap_or(channel);
    match channel.split_once(" : ") {
        Some((ship, owner)) => (ship.trim().to_string(), owner.trim().to_string()),
        None => (channel.to_string(), String::new()),
    }
}

fn ship_fields(c: &Captures) -> Vec<(&'static str, String)> {
    let raw = cap(c, 1);
    let (ship, owner) = ship_channel(&raw);
    vec![("ship", ship), ("owner", owner), ("raw", raw)]
}

fn name1(c: &Captures) -> Vec<(&'static str, String)> {
    vec![("name", trimmed(c, 1))]
}

// Internal kinds for two-line notifications.
const MONEY_SENT_PENDING: &str = "money_sent_pending";
const MONEY_AMOUNT: &str = "money_amount";
const PARTY_JOINED_PENDING: &str = "party_member_joined_pending";
const PARTY_JOIN_CONTINUATION: &str = "party_join_continuation";
const PARTY_LEFT_PENDING: &str = "party_member_left_pending";
const PARTY_LEFT_CONTINUATION: &str = "party_left_continuation";

/// Every pattern, in priority order: when several match one line, the first wins.
const PATTERNS: &[Pattern] = &[
    Pattern { name: "player_login", kind: "player_login",
        regex: r#"nickname="([^"]+)"\s+playerGEID=(\d+)"#,
        extract: |c| vec![("handle", cap(c, 1)), ("geid", cap(c, 2))] },
    Pattern { name: "ship_boarded", kind: "ship_boarded",
        regex: r#"Added notification "You have joined channel '(.+?)'"#, extract: ship_fields },
    Pattern { name: "ship_exited", kind: "ship_exited",
        regex: r#"Added notification "You have left the channel '(.+?)'"#, extract: ship_fields },
    Pattern { name: "contract_accepted", kind: "contract_accepted",
        regex: r#"Added notification "Contract Accepted:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "contract_completed", kind: "contract_completed",
        regex: r#"Added notification "Contract Complete:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "contract_failed", kind: "contract_failed",
        regex: r#"Added notification "Contract Failed:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "qt_target_selected", kind: "qt_target_selected",
        regex: r"Player has selected point (\S+) as their destination",
        extract: |c| vec![("destination", cap(c, 1))] },
    Pattern { name: "qt_arrived", kind: "qt_arrived",
        regex: r"Quantum Drive has arrived at final destination", extract: none },
    Pattern { name: "location_change", kind: "location_change",
        regex: r"<RequestLocationInventory> Player\[([^\]]+)\] requested inventory for Location\[([^\]]+)\]",
        extract: |c| vec![("player", cap(c, 1)), ("location", cap(c, 2))] },
    Pattern { name: "jurisdiction_entered", kind: "jurisdiction_entered",
        regex: r#"Added notification "Entered ([^"]+) Jurisdiction"#,
        extract: |c| vec![("jurisdiction", cap(c, 1))] },
    Pattern { name: "armistice_entered", kind: "armistice_entered",
        regex: r#"Added notification "Entering Armistice Zone"#, extract: none },
    Pattern { name: "armistice_exited", kind: "armistice_exited",
        regex: r#"Added notification "Leaving Armistice Zone"#, extract: none },
    Pattern { name: "monitored_space_entered", kind: "monitored_space_entered",
        regex: r#"Added notification "Entered Monitored Space"#, extract: none },
    Pattern { name: "monitored_space_exited", kind: "monitored_space_exited",
        regex: r#"Added notification "Exited Monitored Space"#, extract: none },
    Pattern { name: "crimestat_increased", kind: "crimestat_increased",
        regex: r#"Added notification "CrimeStat Rating Increased"#, extract: none },
    Pattern { name: "fined", kind: "fined",
        regex: r#"Added notification "Fined (\d+) UEC"#,
        extract: |c| vec![("amount", cap(c, 1)), ("currency", "UEC".into())] },
    // Money sent spans lines: `You sent <name>:` then `<ts> <amount> aUEC`.
    Pattern { name: "money_sent", kind: MONEY_SENT_PENDING,
        regex: r#"Added notification "You sent ([^:]*?):\s*$"#,
        extract: |c| vec![("recipient", trimmed(c, 1))] },
    Pattern { name: "money_amount", kind: MONEY_AMOUNT,
        regex: r"^<[^>]+>\s+(\d+)\s+aUEC\s*$",
        extract: |c| vec![("amount", cap(c, 1))] },
    Pattern { name: "injury", kind: "injury",
        regex: r#"Added notification "(Minor|Moderate|Major|Severe) Injury Detected - ([^-]+) - Tier (\d+)"#,
        extract: |c| vec![("severity", cap(c, 1)), ("body_part", trimmed(c, 2)), ("tier", cap(c, 3))] },
    Pattern { name: "incapacitated", kind: "incapacitated",
        regex: r#"Added notification "Incapacitated:"#, extract: none },
    // The account URN on these lines is deliberately not kept.
    Pattern { name: "insurance_claim", kind: "insurance_claim",
        regex: r"<CWallet::ProcessClaimToNextStep> New Insurance Claim Request.*requestId\s*:\s*(\d+)",
        extract: |c| vec![("request_id", cap(c, 1))] },
    Pattern { name: "insurance_claim_complete", kind: "insurance_claim_complete",
        regex: r"<CWallet::RmMulticastOnProcessClaimCallback> Claim Complete.*result:\s*(\d+)",
        extract: |c| vec![("result", cap(c, 1))] },
    Pattern { name: "blueprint_received", kind: "blueprint_received",
        regex: r#"Added notification "Received Blueprint:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "refinery_complete", kind: "refinery_complete",
        regex: r#"Added notification "A Refinery Work Order has been Completed at (.+?):"#,
        extract: |c| vec![("location", trimmed(c, 1))] },
    Pattern { name: "transaction_complete", kind: "transaction_complete",
        regex: r#"Added notification "Transaction Complete"#, extract: none },
    Pattern { name: "vehicle_impounded", kind: "vehicle_impounded",
        regex: r#"Added notification "Vehicle Impounded:\s*(.+?):"#,
        extract: |c| vec![("reason", trimmed(c, 1))] },
    Pattern { name: "fatal_collision", kind: "fatal_collision",
        regex: r"<FatalCollision> Fatal Collision occured for vehicle (\S+).*Zone:\s*([^,\]]+)",
        extract: |c| vec![("vehicle", cap(c, 1)), ("zone", trimmed(c, 2))] },
    // Keeps the shard only, never the server address.
    Pattern { name: "server_joined", kind: "server_joined",
        regex: r"Join PU.*shard\[([^\]]+)\]",
        extract: |c| vec![("shard", cap(c, 1))] },
    Pattern { name: "rewards_earned", kind: "rewards_earned",
        regex: r#"Added notification "You've earned:\s*(\d+)\s+rewards"#,
        extract: |c| vec![("count", cap(c, 1))] },
    Pattern { name: "mission_ended", kind: "mission_ended",
        regex: r"<MissionEnded> Received MissionEnded push message for: mission_id (\S+) - mission_state (\S+)",
        extract: |c| vec![("mission_id", cap(c, 1)), ("state", cap(c, 2))] },
    Pattern { name: "end_mission", kind: "end_mission",
        regex: r"<EndMission> Ending mission.*MissionId\[([^\]]+)\].*Player\[([^\]]+)\].*CompletionType\[([^\]]+)\].*Reason\[([^\]]+)\]",
        extract: |c| vec![("mission_id", cap(c, 1)), ("player", cap(c, 2)),
                          ("completion_type", cap(c, 3)), ("reason", cap(c, 4))] },
    Pattern { name: "new_objective", kind: "new_objective",
        regex: r#"Added notification "New Objective:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "contract_available", kind: "contract_available",
        regex: r#"Added notification "Contract Available:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "hangar_ready", kind: "hangar_ready",
        regex: r#"Added notification "Hangar Request Completed"#, extract: none },
    Pattern { name: "ship_list_fetched", kind: "ship_list_fetched",
        regex: r"<CEntityComponentShipListProvider::FetchShipData::<lambda_1>.*Received (\d+) player insured entitlements.*player (\d+)",
        extract: |c| vec![("count", cap(c, 1))] },
    Pattern { name: "ships_loaded", kind: "ships_loaded",
        regex: r"<CEntityComponentShipListProvider::FetchOwnedShipsData.*Fetching vehicle list.*completed\. Retrieved (\d+) vehicles",
        extract: |c| vec![("count", cap(c, 1))] },
    Pattern { name: "qt_fuel_requested", kind: "qt_fuel_requested",
        regex: r"<Player Requested Fuel to Quantum Target - Local>.*destination (\S+)",
        extract: |c| vec![("destination", cap(c, 1))] },
    Pattern { name: "emergency_services", kind: "emergency_services",
        regex: r#"Added notification "Standby, Local Emergency Services"#, extract: none },
    // Keeps the counts and status only, never the account URN.
    Pattern { name: "entitlement_reconciliation", kind: "entitlement_reconciliation",
        regex: r"<ReconcileAccountUpdateNotification>.*details ([^-]+).*status (\S+) - phase (\S+)",
        extract: |c| vec![("details", trimmed(c, 1)), ("status", cap(c, 2)), ("phase", cap(c, 3))] },
    Pattern { name: "contract_shared", kind: "contract_shared",
        regex: r#"Added notification "Contract Shared:\s*(.+?):\s*""#, extract: name1 },
    Pattern { name: "objective_complete", kind: "objective_complete",
        regex: r#"Added notification "Objective Complete:\s*(.+?)(?::\s*"|$)"#,
        extract: |c| vec![("description", trimmed(c, 1))] },
    Pattern { name: "objective_withdrawn", kind: "objective_withdrawn",
        regex: r#"Added notification "Objective Withdrawn:\s*(.+?):\s*""#,
        extract: |c| vec![("description", trimmed(c, 1))] },
    Pattern { name: "armistice_exiting", kind: "armistice_exiting",
        regex: r#"Added notification "Exiting Armistice Zone"#, extract: none },
    Pattern { name: "private_property_entered", kind: "private_property_entered",
        regex: r#"Added notification "Entering Private Property"#, extract: none },
    Pattern { name: "private_property_exited", kind: "private_property_exited",
        regex: r#"Added notification "Leaving Private Property"#, extract: none },
    Pattern { name: "restricted_area_warning", kind: "restricted_area_warning",
        regex: r#"Added notification "Restricted Area - Vehicles Will Be Impounded"#, extract: none },
    Pattern { name: "restricted_area_exited", kind: "restricted_area_exited",
        regex: r#"Added notification "Leaving Restricted Area"#, extract: none },
    Pattern { name: "monitored_space_down", kind: "monitored_space_down",
        regex: r#"Added notification "Monitored Space Down"#, extract: none },
    Pattern { name: "monitored_space_restored", kind: "monitored_space_restored",
        regex: r#"Added notification "Monitored Space Restored"#, extract: none },
    Pattern { name: "crime_committed", kind: "crime_committed",
        regex: r#"Added notification "Crime Committed:\s*(.+?)(?::\s*"|$)"#,
        extract: |c| vec![("crime", trimmed(c, 1))] },
    // Party join and leave span lines: a header, then `<ts> <name> has joined/left ...`.
    Pattern { name: "party_member_joined", kind: PARTY_JOINED_PENDING,
        regex: r#"Added notification "New Member Joined"#, extract: none },
    Pattern { name: "party_join_continuation", kind: PARTY_JOIN_CONTINUATION,
        regex: r"^<[^>]+>\s+(\S+) has joined (?:the (?:channel|group) '|the party\.)",
        extract: |c| vec![("player", cap(c, 1))] },
    Pattern { name: "party_member_left", kind: PARTY_LEFT_PENDING,
        regex: r#"Added notification "Member Left"#, extract: none },
    Pattern { name: "party_left_continuation", kind: PARTY_LEFT_CONTINUATION,
        regex: r"^<[^>]+>\s+(\S+) has left the party\.",
        extract: |c| vec![("player", cap(c, 1))] },
    Pattern { name: "party_disbanded", kind: "party_disbanded",
        regex: r#"Added notification "Party Disbanded"#, extract: none },
    Pattern { name: "low_fuel", kind: "low_fuel",
        regex: r#"Added notification "Low Fuel"#, extract: none },
    Pattern { name: "journal_entry_added", kind: "journal_entry_added",
        regex: r#"Added notification "Journal Entry Added:\s*(.+?):\s*""#,
        extract: |c| vec![("entry", trimmed(c, 1))] },
    Pattern { name: "player_spawned", kind: "player_spawned",
        regex: r"\[CSessionManager::OnClientSpawned\] Spawned!", extract: none },
    Pattern { name: "actor_death", kind: "actor_death",
        regex: r"<\[ActorState\] Dead>.*Actor '([^']+)'.*ejected from zone '([^']+)'",
        extract: |c| vec![("actor", cap(c, 1)), ("zone", cap(c, 2))] },
    Pattern { name: "med_bed_heal", kind: "med_bed_heal",
        regex: r"<MED BED HEAL> Actor: (\S+).*med bed name: ([^,]+), vehicle name: ([^,]+), head: (true|false) torso: (true|false) leftArm: (true|false) rightArm: (true|false) leftLeg: (true|false) rightLeg: (true|false)",
        extract: |c| vec![("actor", cap(c, 1)), ("bed_name", trimmed(c, 2)), ("vehicle", trimmed(c, 3)),
                          ("head", cap(c, 4)), ("torso", cap(c, 5)), ("left_arm", cap(c, 6)),
                          ("right_arm", cap(c, 7)), ("left_leg", cap(c, 8)), ("right_leg", cap(c, 9))] },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    MoneySent,
    PartyJoined,
    PartyLeft,
}

/// Turns `Game.log` lines into events. Keeps the state of a notification
/// the game split over two lines, so feed it every line, in order.
pub struct Parser {
    set: RegexSet,
    regexes: Vec<Regex>,
    pending: Pending,
    recipient: String,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        let sources: Vec<&str> = PATTERNS.iter().map(|p| p.regex).collect();
        Self {
            set: RegexSet::new(&sources).expect("Game.log patterns compile"),
            regexes: sources.iter().map(|s| Regex::new(s).expect("Game.log pattern compiles")).collect(),
            pending: Pending::None,
            recipient: String::new(),
        }
    }

    /// Names of every pattern, in priority order.
    pub fn pattern_names() -> impl Iterator<Item = &'static str> {
        PATTERNS.iter().map(|p| p.name)
    }

    /// Parses one line (with or without its line ending). Returns an event
    /// when the line completes one.
    pub fn parse(&mut self, line: &str) -> Option<Event> {
        let line = line.trim_end_matches(['\r', '\n']);
        let index = self.set.matches(line).iter().next()?;
        let pattern = &PATTERNS[index];
        let caps = self.regexes[index].captures(line)?;
        let fields = (pattern.extract)(&caps);
        let timestamp = timestamp(line);

        let event = |kind: &'static str, data: Vec<(&'static str, String)>| Event {
            kind,
            source: Source::Log,
            timestamp,
            data: data.into_iter().collect(),
        };
        let take = |fields: Vec<(&'static str, String)>, key: &str| {
            fields.into_iter().find(|(k, _)| *k == key).map(|(_, v)| v).unwrap_or_default()
        };

        match pattern.kind {
            MONEY_SENT_PENDING => {
                self.pending = Pending::MoneySent;
                self.recipient = take(fields, "recipient");
                None
            }
            MONEY_AMOUNT => {
                if self.pending != Pending::MoneySent {
                    return None;
                }
                let recipient = std::mem::take(&mut self.recipient);
                self.pending = Pending::None;
                Some(event("money_sent", vec![
                    ("recipient", recipient),
                    ("amount", take(fields, "amount")),
                    ("currency", "aUEC".into()),
                ]))
            }
            PARTY_JOINED_PENDING => {
                self.pending = Pending::PartyJoined;
                None
            }
            PARTY_JOIN_CONTINUATION => {
                if self.pending != Pending::PartyJoined {
                    return None;
                }
                self.pending = Pending::None;
                Some(event("party_member_joined", vec![("player", take(fields, "player"))]))
            }
            PARTY_LEFT_PENDING => {
                self.pending = Pending::PartyLeft;
                None
            }
            PARTY_LEFT_CONTINUATION => {
                if self.pending != Pending::PartyLeft {
                    return None;
                }
                self.pending = Pending::None;
                Some(event("party_member_left", vec![("player", take(fields, "player"))]))
            }
            kind => {
                // Any other event ends a two-line notification that never finished.
                self.pending = Pending::None;
                self.recipient.clear();
                Some(event(kind, fields))
            }
        }
    }
}

/// Reads the `<2026-03-18T18:30:55.361Z>` timestamp at the start of a line.
fn timestamp(line: &str) -> Option<DateTime<Utc>> {
    if line.len() < 28 || !line.starts_with('<') {
        return None;
    }
    let end = line.find('>')?;
    DateTime::parse_from_rfc3339(&line[1..end]).ok().map(|t| t.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Event {
        Parser::new().parse(line).unwrap_or_else(|| panic!("no event from: {line}"))
    }

    fn data(e: &Event, key: &str) -> String {
        e.get(key).to_string()
    }

    #[test]
    fn every_pattern_compiles_and_names_are_unique() {
        let p = Parser::new();
        assert_eq!(p.regexes.len(), PATTERNS.len());
        let mut names: Vec<_> = Parser::pattern_names().collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), PATTERNS.len());
    }

    #[test]
    fn player_login() {
        let e = one(r#"<2026-12-19T04:55:30.123Z> [Notice] <AccountLoginCharacterStatus_Character> Character: createdAt 1 - updatedAt 2 - geid 3 - accountId 4 - name TestPilot - state STATE_CURRENT nickname="TestPilot" playerGEID=200000000002 uptime_secs=12.3"#);
        assert_eq!(e.kind, "player_login");
        assert_eq!(data(&e, "handle"), "TestPilot");
        assert_eq!(data(&e, "geid"), "200000000002");
        assert_eq!(e.timestamp.unwrap().to_rfc3339(), "2026-12-19T04:55:30.123+00:00");
    }

    #[test]
    fn ship_boarded_splits_ship_and_owner() {
        // The 5.0 log, 19 Dec 2026.
        let e = one(r#"<2026-12-19T05:04:02.513Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have joined channel 'Origin M60 : TestPilot'."#);
        assert_eq!(e.kind, "ship_boarded");
        assert_eq!(data(&e, "ship"), "Origin M60");
        assert_eq!(data(&e, "owner"), "TestPilot");

        // Older builds sent the localisation key instead of the name.
        let e = one(r#"<2026-12-19T05:00:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have joined channel '@vehicle_NameORIG_m60 : TestPilot'." [123]"#);
        assert_eq!(e.kind, "ship_boarded");
        assert_eq!(data(&e, "ship"), "ORIG_m60");
        assert_eq!(data(&e, "owner"), "TestPilot");
        assert_eq!(data(&e, "raw"), "@vehicle_NameORIG_m60 : TestPilot");
    }

    #[test]
    fn money_sent_joins_three_lines() {
        // The 5.0 log, 19 Dec 2026, session 1.
        let mut p = Parser::new();
        assert_eq!(p.parse("<2026-12-19T05:09:08.120Z> [Notice] <SHUDEvent_OnNotification> Added notification \"You sent OtherPilot:\r\n"), None);
        let e = p.parse("<2026-12-19T05:09:08.120Z> 200 aUEC\r\n").expect("money_sent");
        assert_eq!(e.kind, "money_sent");
        assert_eq!(data(&e, "recipient"), "OtherPilot");
        assert_eq!(data(&e, "amount"), "200");
        assert_eq!(data(&e, "currency"), "aUEC");
        assert_eq!(p.parse(" : \" [42] to queue. New queue size: 1, MissionId: [], ObjectiveId: [] [Team_CoreGameplayFeatures][Notifications]"), None);
    }

    #[test]
    fn amount_line_without_a_send_is_ignored() {
        assert_eq!(Parser::new().parse("<2026-12-19T05:09:08.120Z> 200 aUEC"), None);
    }

    #[test]
    fn another_event_drops_an_unfinished_send() {
        let mut p = Parser::new();
        p.parse(r#"<2026-12-19T05:09:08.120Z> Added notification "You sent OtherPilot:"#);
        p.parse(r#"<2026-12-19T05:09:09.000Z> Added notification "Transaction Complete""#);
        assert_eq!(p.parse("<2026-12-19T05:09:10.000Z> 200 aUEC"), None);
    }

    #[test]
    fn party_join_and_leave() {
        let mut p = Parser::new();
        assert_eq!(p.parse(r#"<2026-12-19T05:00:00.000Z> Added notification "New Member Joined: "#), None);
        let e = p.parse("<2026-12-19T05:00:00.000Z> OtherPilot has joined the party.").unwrap();
        assert_eq!((e.kind, data(&e, "player").as_str()), ("party_member_joined", "OtherPilot"));

        assert_eq!(p.parse(r#"<2026-12-19T05:01:00.000Z> Added notification "Member Left: "#), None);
        let e = p.parse("<2026-12-19T05:01:00.000Z> OtherPilot has left the party.").unwrap();
        assert_eq!((e.kind, data(&e, "player").as_str()), ("party_member_left", "OtherPilot"));
    }

    #[test]
    fn server_joined_keeps_shard_only() {
        let e = one("<2026-12-19T04:58:00.000Z> [Notice] <Join PU> address[1.2.3.4] port[64300] shard[pub_euw1b_11234567_100] locationId[-1]");
        assert_eq!(e.kind, "server_joined");
        assert_eq!(e.data.len(), 1);
        assert_eq!(data(&e, "shard"), "pub_euw1b_11234567_100");
    }

    #[test]
    fn jurisdiction_and_fines() {
        let e = one(r#"<t> Added notification "Entered microTech Jurisdiction: ""#);
        assert_eq!((e.kind, data(&e, "jurisdiction").as_str()), ("jurisdiction_entered", "microTech"));
        assert_eq!(e.timestamp, None);
        let e = one(r#"Added notification "Fined 5000 UEC: ""#);
        assert_eq!((e.kind, data(&e, "amount").as_str()), ("fined", "5000"));
    }

    #[test]
    fn objective_complete_with_and_without_trailer() {
        let e = one(r#"Added notification "Objective Complete: Deliver 2 SCU: ""#);
        assert_eq!(data(&e, "description"), "Deliver 2 SCU");
        let e = one(r#"Added notification "Objective Complete: Deliver 2 SCU"#);
        assert_eq!(data(&e, "description"), "Deliver 2 SCU");
    }

    #[test]
    fn med_bed_heal_fields() {
        let e = one("<MED BED HEAL> Actor: TestPilot [1], med bed name: Bed_A, vehicle name: Carrack, head: true torso: false leftArm: false rightArm: true leftLeg: false rightLeg: false");
        assert_eq!(e.kind, "med_bed_heal");
        assert_eq!(data(&e, "bed_name"), "Bed_A");
        assert_eq!(data(&e, "vehicle"), "Carrack");
        assert_eq!(data(&e, "right_arm"), "true");
    }

    #[test]
    fn unrelated_line_gives_nothing() {
        assert_eq!(Parser::new().parse("<2026-12-19T05:00:00.000Z> [Notice] <Something> nothing to see"), None);
    }
}
