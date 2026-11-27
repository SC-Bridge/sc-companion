package telemetry

import (
	"time"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// Snapshot is a flat, frontend-friendly view of the latest telemetry frame.
// Covers every continuous-state field named in
// docs/telemetry-bridge/design.md — the full frame (every proto field) is
// available from the raw *telemetryv1.TelemetryStreamResponse if a future
// consumer ever needs more.
//
// Not every field is populated on every build/channel — the schema itself
// grows release to release (see docs/telemetry-bridge/findings.md § What
// community telemetry projects reveal). A zero value here can mean "really
// zero" or "this build's wire schema doesn't have this field at all";
// Snapshot does not currently distinguish the two.
type Snapshot struct {
	Connected bool      `json:"connected"`
	UpdatedAt time.Time `json:"updatedAt"`

	// Vehicle identity and hull.
	ShipName   string  `json:"shipName,omitempty"`
	ShipClass  string  `json:"shipClass,omitempty"`
	ShipHealth float32 `json:"shipHealth,omitempty"`
	LightsOn   bool    `json:"lightsOn,omitempty"`

	// Shields.
	ShieldLevel float32   `json:"shieldLevel,omitempty"`
	ShieldFaces []float32 `json:"shieldFaces,omitempty"`

	// Master mode (NAV/SCM/STEALTH).
	MasterMode        string `json:"masterMode,omitempty"`
	MasterModeSpooled bool   `json:"masterModeSpooled,omitempty"`

	// Doors.
	DoorOpenState string `json:"doorOpenState,omitempty"`
	DoorLockState string `json:"doorLockState,omitempty"`

	// Annunciator warning lights, keyed pwr/wpn/thr/shld/cool/qdrv/radr/prox/hit/misl.
	Annunciators map[string]string `json:"annunciators,omitempty"`

	// Flight instruments.
	FuelHydrogen float32 `json:"fuelHydrogen,omitempty"`
	FuelQuantum  float32 `json:"fuelQuantum,omitempty"`
	Speed        float32 `json:"speed,omitempty"`

	// Quantum travel.
	QuantumTravelState        string  `json:"quantumTravelState,omitempty"`
	QuantumSpoolRatio         float32 `json:"quantumSpoolRatio,omitempty"`
	QuantumCalibrationRatio   float32 `json:"quantumCalibrationRatio,omitempty"`
	QuantumDestination        string  `json:"quantumDestination,omitempty"`
	QuantumEtaSeconds         float32 `json:"quantumEtaSeconds,omitempty"`
	QuantumRemainingDistanceM float64 `json:"quantumRemainingDistanceM,omitempty"`

	// Actor (player) state and vitals.
	PlayerHealth float32 `json:"playerHealth,omitempty"`
	PlayerOxygen float32 `json:"playerOxygen,omitempty"`
	PlayerName   string  `json:"playerName,omitempty"`
	Locomotion   string  `json:"locomotion,omitempty"`
	CrewRole     string  `json:"crewRole,omitempty"`
	SeatName     string  `json:"seatName,omitempty"`
	UecBalance   int64   `json:"uecBalance,omitempty"`
	CrimeStat    uint32  `json:"crimeStat,omitempty"`

	// Game/session diagnostics.
	FPS       float32 `json:"fps,omitempty"`
	PingMs    float32 `json:"pingMs,omitempty"`
	ShardID   string  `json:"shardId,omitempty"`
	ShardName string  `json:"shardName,omitempty"`
}

// FromFrame flattens a raw TelemetryStreamResponse into a Snapshot.
func FromFrame(frame *telemetryv1.TelemetryStreamResponse) Snapshot {
	snap := Snapshot{
		Connected: true,
		UpdatedAt: time.Now(),
	}
	if frame == nil {
		return snap
	}

	if v := frame.GetVehicle().GetState(); v != nil {
		snap.ShipName = v.GetName()
		snap.ShipClass = v.GetClassName()
		snap.ShipHealth = v.GetHealth()
		snap.LightsOn = v.GetLightsEnabled()

		if shields := v.GetShields(); shields != nil {
			snap.ShieldLevel = shields.GetLevel()
			snap.ShieldFaces = shields.GetFaces()
		}
		if mm := v.GetMasterMode(); mm != nil {
			snap.MasterMode = mm.GetMode().String()
			snap.MasterModeSpooled = mm.GetSpooled()
		}
		if doors := v.GetDoors(); doors != nil {
			snap.DoorOpenState = doors.GetOpenState().String()
			snap.DoorLockState = doors.GetLockState().String()
		}
		if ann := v.GetAnnunciators(); ann != nil {
			snap.Annunciators = map[string]string{
				"pwr":  ann.GetPwr().String(),
				"wpn":  ann.GetWpn().String(),
				"thr":  ann.GetThr().String(),
				"shld": ann.GetShld().String(),
				"cool": ann.GetCool().String(),
				"qdrv": ann.GetQdrv().String(),
				"radr": ann.GetRadr().String(),
				"prox": ann.GetProx().String(),
				"hit":  ann.GetHit().String(),
				"misl": ann.GetMisl().String(),
			}
		}
		if instr := v.GetFlight().GetInstruments(); instr != nil {
			snap.FuelHydrogen = instr.GetHydrogenFuel()
			snap.FuelQuantum = instr.GetQuantumFuel()
			snap.Speed = instr.GetSpeed()
		}
		if qt := v.GetQuantumTravel(); qt != nil {
			snap.QuantumTravelState = qt.GetState().String()
			snap.QuantumSpoolRatio = qt.GetSpoolRatio()
			snap.QuantumCalibrationRatio = qt.GetCalibrationRatio()
			snap.QuantumDestination = qt.GetDestination().GetDisplayName()
			snap.QuantumEtaSeconds = qt.GetEtaSeconds()
			snap.QuantumRemainingDistanceM = qt.GetRemainingDistanceM()
		}
	}

	if a := frame.GetActor().GetState(); a != nil {
		snap.PlayerName = a.GetPlayerName()
		snap.Locomotion = a.GetLocomotion().String()
		snap.CrewRole = a.GetCrewRole().String()
		snap.SeatName = a.GetSeatName()
		snap.UecBalance = a.GetUecBalance()
		snap.CrimeStat = a.GetCrimeStat()
	}
	if vitals := frame.GetActor().GetVitals(); vitals != nil {
		snap.PlayerHealth = vitals.GetHealth().GetCurrent()
		snap.PlayerOxygen = vitals.GetOxygen().GetCurrent()
	}

	if g := frame.GetGame().GetDebug(); g != nil {
		snap.FPS = g.GetFps()
		snap.PingMs = g.GetNetwork().GetPingMs()
		snap.ShardID = g.GetShardId()
		snap.ShardName = g.GetShardName()
	}

	return snap
}
