package telemetry

import (
	"context"
	"encoding/xml"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

// The game saves its telemetry passphrase under this profile attribute
// (Options > Comms). CIG's own Stream Deck plugin reads the same attribute.
const profilePassphraseAttr = "GameTelemetryPassphrase"

const maxPassphraseLen = 128

// ProfileAttributesPath returns the game profile file for the channel folder
// (LIVE, PTU, ...) that holds the given Game.log, or "" when no log path is known.
func ProfileAttributesPath(gameLogPath string) string {
	if gameLogPath == "" {
		return ""
	}
	return filepath.Join(filepath.Dir(gameLogPath), "user", "client", "0", "Profiles", "default", "attributes.xml")
}

// ReadProfilePassphrase returns the telemetry passphrase saved in a game
// profile file. A missing file or attribute returns "" with no error: older
// builds have no passphrase and need none.
func ReadProfilePassphrase(path string) (string, error) {
	f, err := os.Open(path)
	if errors.Is(err, fs.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", err
	}
	defer f.Close()

	var doc struct {
		Attrs []struct {
			Name  string `xml:"name,attr"`
			Value string `xml:"value,attr"`
		} `xml:"Attr"`
	}
	if err := xml.NewDecoder(f).Decode(&doc); err != nil {
		return "", fmt.Errorf("parse %s: %w", path, err)
	}
	for _, a := range doc.Attrs {
		if a.Name == profilePassphraseAttr {
			return a.Value, nil
		}
	}
	return "", nil
}

// validatePassphrase applies the game's own rule: up to 128 printable ASCII
// characters, with no space at either end.
func validatePassphrase(p string) error {
	if len(p) > maxPassphraseLen {
		return fmt.Errorf("longer than %d characters", maxPassphraseLen)
	}
	for i := 0; i < len(p); i++ {
		if p[i] < 0x20 || p[i] > 0x7e {
			return errors.New("holds characters other than printable ASCII")
		}
	}
	if strings.TrimSpace(p) != p {
		return errors.New("starts or ends with a space")
	}
	return nil
}

// bearerCredentials sends the passphrase as `authorization: Bearer <p>` on
// every call. The game's server is plaintext on loopback, so transport
// security is not required.
type bearerCredentials struct{ passphrase string }

func (b bearerCredentials) GetRequestMetadata(context.Context, ...string) (map[string]string, error) {
	return map[string]string{"authorization": "Bearer " + b.passphrase}, nil
}

func (bearerCredentials) RequireTransportSecurity() bool { return false }
