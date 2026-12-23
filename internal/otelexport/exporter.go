// Package otelexport is sc-companion's generic, player-configured OTLP
// exporter — off by default, forwards everything captured (both discrete
// events and continuous telemetry state) to whatever collector the player
// points it at, independent of the SC Bridge sync allowlist. See
// docs/telemetry-bridge/design.md § OTEL export.
package otelexport

import (
	"context"
	"log/slog"
	"strings"
	"sync"
	"time"

	"go.opentelemetry.io/otel/attribute"
	"go.opentelemetry.io/otel/exporters/otlp/otlplog/otlploghttp"
	"go.opentelemetry.io/otel/exporters/otlp/otlpmetric/otlpmetrichttp"
	otellog "go.opentelemetry.io/otel/log"
	otelmetric "go.opentelemetry.io/otel/metric"
	sdklog "go.opentelemetry.io/otel/sdk/log"
	sdkmetric "go.opentelemetry.io/otel/sdk/metric"
	"go.opentelemetry.io/otel/sdk/resource"

	"github.com/SC-Bridge/sc-companion/internal/events"
	"github.com/SC-Bridge/sc-companion/internal/telemetry"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// Config controls the OTLP exporter. Off by default — every player gets
// the capability, nobody pays for it (in exposure or behavior) unless they
// opt in.
type Config struct {
	Enabled  bool
	Endpoint string
	Headers  map[string]string
}

// Exporter forwards captured data to a player-configured OTLP collector.
// Every method is safe to call whether or not Start actually initialized
// anything — a disabled/unconfigured Exporter is just a no-op.
type Exporter struct {
	cfg Config

	loggerProvider *sdklog.LoggerProvider
	logger         otellog.Logger

	meterProvider *sdkmetric.MeterProvider
	meter         otelmetric.Meter

	mu     sync.Mutex
	gauges map[string]otelmetric.Float64Gauge
}

// New creates an Exporter. Nothing is initialized until Start is called.
func New(cfg Config) *Exporter {
	return &Exporter{cfg: cfg, gauges: make(map[string]otelmetric.Float64Gauge)}
}

// collectorBase turns the configured endpoint into the collector's base URL,
// as OTEL_EXPORTER_OTLP_ENDPOINT is meant: a trailing "/", "/v1/logs" or
// "/v1/metrics" is removed, and Start adds each signal's own path back. The
// SDK's WithEndpointURL uses a URL's path as it is, so passing the endpoint
// straight to both exporters sent logs and metrics alike to "/" for a base
// URL, or both to one signal's path.
func collectorBase(endpoint string) string {
	base := strings.TrimRight(strings.TrimSpace(endpoint), "/")
	for _, signal := range []string{"/v1/logs", "/v1/metrics"} {
		if trimmed, ok := strings.CutSuffix(base, signal); ok {
			return trimmed
		}
	}
	return base
}

// Start initializes the OTLP log and metric pipelines, using the Go
// OpenTelemetry SDK's own standard HTTP exporters and batch
// processor/periodic reader — no bespoke retry or queueing logic here, by
// design (see docs/telemetry-bridge/design.md § OTEL export). A no-op
// (returns nil immediately) when disabled or no endpoint is configured.
func (e *Exporter) Start(ctx context.Context) error {
	if !e.cfg.Enabled || e.cfg.Endpoint == "" {
		return nil
	}

	res := resource.Default()
	base := collectorBase(e.cfg.Endpoint)

	logExp, err := otlploghttp.New(ctx,
		otlploghttp.WithEndpointURL(base+"/v1/logs"),
		otlploghttp.WithHeaders(e.cfg.Headers),
	)
	if err != nil {
		return err
	}
	e.loggerProvider = sdklog.NewLoggerProvider(
		sdklog.WithProcessor(sdklog.NewBatchProcessor(logExp)),
		sdklog.WithResource(res),
	)
	e.logger = e.loggerProvider.Logger("sc-companion")

	metricExp, err := otlpmetrichttp.New(ctx,
		otlpmetrichttp.WithEndpointURL(base+"/v1/metrics"),
		otlpmetrichttp.WithHeaders(e.cfg.Headers),
	)
	if err != nil {
		return err
	}
	e.meterProvider = sdkmetric.NewMeterProvider(
		sdkmetric.WithReader(sdkmetric.NewPeriodicReader(metricExp)),
		sdkmetric.WithResource(res),
	)
	e.meter = e.meterProvider.Meter("sc-companion")

	return nil
}

// Shutdown flushes in-flight data and closes the OTLP pipelines. Safe to
// call even if Start was a no-op. This is what makes "nothing left in
// flight" true on opt-out — see
// docs/telemetry-bridge/flows/player-opts-into-otel-export.md.
func (e *Exporter) Shutdown(ctx context.Context) error {
	var firstErr error
	if e.loggerProvider != nil {
		if err := e.loggerProvider.Shutdown(ctx); err != nil && firstErr == nil {
			firstErr = err
		}
	}
	if e.meterProvider != nil {
		if err := e.meterProvider.Shutdown(ctx); err != nil && firstErr == nil {
			firstErr = err
		}
	}
	return firstErr
}

// OnDiscreteEvent exports one discrete event (any Source — log- or
// telemetry-derived, sync-allowlisted or not) as one OTLP log record.
// Register as an events.Bus subscriber. Deliberately unfiltered by the SC
// Bridge sync allowlist — see docs/telemetry-bridge/design.md § Trade-offs.
func (e *Exporter) OnDiscreteEvent(evt events.Event) {
	if e.logger == nil {
		return
	}

	var record otellog.Record
	record.SetTimestamp(evt.Timestamp)
	record.SetObservedTimestamp(time.Now())
	record.SetEventName(evt.Type)
	record.SetBody(attribute.StringValue(evt.Type))
	record.AddAttributes(
		attribute.String("event.type", evt.Type),
		attribute.String("event.source", evt.Source),
	)
	for k, v := range evt.Data {
		record.AddAttributes(attribute.String("event.data."+k, v))
	}

	e.logger.Emit(context.Background(), record)
}

// OnStateFrame exports the numeric continuous-state fields in a telemetry
// frame as OTLP gauge metrics — numeric time series are what a metric is
// for, as opposed to the discrete occurrences OnDiscreteEvent handles.
// Register as a telemetry.StateBus subscriber.
func (e *Exporter) OnStateFrame(frame *telemetryv1.TelemetryStreamResponse) {
	if e.meter == nil {
		return
	}
	snap := telemetry.FromFrame(frame)
	ctx := context.Background()

	e.recordGauge(ctx, "sc_telemetry_vehicle_shield_level", float64(snap.ShieldLevel))
	e.recordGauge(ctx, "sc_telemetry_vehicle_health", float64(snap.ShipHealth))
	e.recordGauge(ctx, "sc_telemetry_vehicle_fuel_hydrogen", float64(snap.FuelHydrogen))
	e.recordGauge(ctx, "sc_telemetry_vehicle_fuel_quantum", float64(snap.FuelQuantum))
	e.recordGauge(ctx, "sc_telemetry_vehicle_speed", float64(snap.Speed))
	e.recordGauge(ctx, "sc_telemetry_actor_health", float64(snap.PlayerHealth))
	e.recordGauge(ctx, "sc_telemetry_actor_oxygen", float64(snap.PlayerOxygen))
	e.recordGauge(ctx, "sc_telemetry_game_fps", float64(snap.FPS))
	e.recordGauge(ctx, "sc_telemetry_game_ping_ms", float64(snap.PingMs))
}

func (e *Exporter) recordGauge(ctx context.Context, name string, value float64) {
	gauge, err := e.gaugeFor(name)
	if err != nil {
		slog.Error("otel: create gauge", "name", name, "error", err)
		return
	}
	gauge.Record(ctx, value)
}

func (e *Exporter) gaugeFor(name string) (otelmetric.Float64Gauge, error) {
	e.mu.Lock()
	defer e.mu.Unlock()

	if g, ok := e.gauges[name]; ok {
		return g, nil
	}
	g, err := e.meter.Float64Gauge(name)
	if err != nil {
		return nil, err
	}
	e.gauges[name] = g
	return g, nil
}
