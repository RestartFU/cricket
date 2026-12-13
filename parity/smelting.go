package main

import (
	"encoding/json"
	"io"
	"log/slog"
	"os"
	"sort"
	"time"

	"github.com/df-mc/dragonfly/server"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/world"
)

func writeRows(file string, rows [][]any) {
	sort.Slice(rows, func(i, j int) bool {
		a, b := rows[i], rows[j]
		if a[0] == b[0] {
			return a[1].(int16) < b[1].(int16)
		}
		return a[0].(string) < b[0].(string)
	})
	data, err := json.Marshal(rows)
	if err != nil {
		panic(err)
	}
	if err = os.WriteFile(file, data, 0644); err != nil {
		panic(err)
	}
}

func main() {
	server.Config{DisableResourceBuilding: true, Log: slog.New(slog.NewTextHandler(io.Discard, nil))}.New()
	var smelting, fuels [][]any
	for _, it := range world.Items() {
		name, meta := it.EncodeItem()
		if smelt, ok := it.(item.Smeltable); ok {
			info := smelt.SmeltInfo()
			if !info.Product.Empty() {
				out, variant := info.Product.Item().EncodeItem()
				smelting = append(smelting, []any{name, meta, out, variant, info.Product.Count(), info.Experience, info.Food, info.Ores})
			}
		}
		if fuel, ok := it.(item.Fuel); ok {
			info := fuel.FuelInfo()
			ticks := info.Duration / (50 * time.Millisecond)
			if ticks > 0 {
				out, variant := "", int16(0)
				if !info.Residue.Empty() {
					out, variant = info.Residue.Item().EncodeItem()
				}
				fuels = append(fuels, []any{name, meta, ticks, out, variant})
			}
		}
	}
	writeRows("smelting.json", smelting)
	writeRows("fuels.json", fuels)
}
