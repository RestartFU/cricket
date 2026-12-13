package main

import (
	"encoding/json"
	"io"
	"log/slog"
	"os"
	"sort"

	"github.com/df-mc/dragonfly/server"
	"github.com/df-mc/dragonfly/server/entity/effect"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/world"
)

type consumer struct {
	item.Consumer `json:"-"`
	Name          string
	Meta          int16
	Food          int
	Saturation    float64
	Duration      int64
	Always        bool
	Residue       string
	Variant       int16
	Buffs         [][3]int
}

func (c *consumer) Saturate(f int, s float64) { c.Food = f; c.Saturation = s }
func (c *consumer) Absorption() float64       { return 0 }
func (c *consumer) SetAbsorption(float64)     {}
func (c *consumer) Effects() []effect.Effect  { return nil }
func (c *consumer) RemoveEffect(effect.Type)  {}
func (c *consumer) AddEffect(e effect.Effect) {
	switch c.Name {
	case "minecraft:rotten_flesh", "minecraft:poisonous_potato", "minecraft:chicken":
		return
	}
	id, ok := effect.ID(e.Type())
	if !ok {
		panic("unknown effect")
	}
	c.Buffs = append(c.Buffs, [3]int{id, e.Level(), int(e.Duration() / 50000000)})
}
func main() {
	server.Config{DisableResourceBuilding: true, Log: slog.New(slog.NewTextHandler(io.Discard, nil))}.New()
	rows := []consumer{}
	for _, it := range world.Items() {
		v, ok := it.(item.Consumable)
		if !ok {
			continue
		}
		if b, ok := it.(interface{ CanConsume() bool }); ok && !b.CanConsume() {
			continue
		}
		name, meta := it.EncodeItem()
		c := consumer{Name: name, Meta: meta, Duration: v.ConsumeDuration().Milliseconds(), Always: v.AlwaysConsumable(), Buffs: [][3]int{}}
		result := v.Consume(nil, &c)
		if !result.Empty() {
			c.Residue, c.Variant = result.Item().EncodeItem()
		}
		rows = append(rows, c)
	}
	sort.Slice(rows, func(i, j int) bool {
		return rows[i].Name < rows[j].Name || rows[i].Name == rows[j].Name && rows[i].Meta < rows[j].Meta
	})
	if err := json.NewEncoder(os.Stdout).Encode(rows); err != nil {
		panic(err)
	}
}
