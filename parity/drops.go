package main

import (
	"encoding/json"
	"github.com/df-mc/dragonfly/server/block"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/item/enchantment"
	"github.com/df-mc/dragonfly/server/world"
	"os"
)

type stack struct {
	Name  string
	Meta  int16
	Count int
}
type rule struct {
	XP           block.XPDropRange
	Kind         string
	Normal, Silk []stack
}

func stacks(drops []item.Stack) []stack {
	out := []stack{}
	for _, s := range drops {
		if s.Empty() {
			continue
		}
		name, meta := s.Item().EncodeItem()
		out = append(out, stack{name, meta, s.Count()})
	}
	return out
}
func main() {
	br := world.DefaultBlockRegistry
	br.Finalize()
	rules := map[uint32]rule{}
	silk := []item.Enchantment{item.NewEnchantment(enchantment.SilkTouch, 1)}
	for i, b := range br.Blocks() {
		bb, ok := b.(block.Breakable)
		if !ok {
			continue
		}
		hash, _ := br.RuntimeIDToHash(uint32(i))
		info := bb.BreakInfo()
		r := rule{XP: info.XPDrops, Normal: []stack{}, Silk: []stack{}}
		set := func(kind string, it world.Item) {
			name, meta := it.EncodeItem()
			r.Kind = kind
			r.Normal = []stack{{name, meta, 1}}
			r.Silk = r.Normal
		}
		switch v := b.(type) {
		case block.Gravel:
			set("gravel", v)
		case block.Blackstone:
			set("blackstone", v)
		case block.DeadBush:
			set("dead_bush", v)
		case block.Cobweb:
			set("web", v)
		case block.CocoaBean:
			set("plain", v)
			if v.Age == 2 {
				r.Kind = "cocoa"
			}
		case block.NetherWart:
			set("plain", v)
			if v.Age >= 3 {
				r.Kind = "wart"
			}
		case block.Potato:
			set("plain", v)
			if v.Growth >= 7 {
				r.Kind = "potato"
			}
		case block.Carrot:
			set("plain", v)
			if v.Growth >= 7 {
				r.Kind = "carrot"
			}
		case block.WheatSeeds:
			set("plain", v)
			if v.Growth >= 7 {
				r.Kind = "wheat"
			}
		case block.BeetrootSeeds:
			set("plain", v)
			if v.Growth >= 7 {
				r.Kind = "beetroot"
			}
		case block.Leaves:
			set("leaves", v)
			if sap, ok := v.Type.Sapling(); ok {
				name, meta := (block.Sapling{Type: sap}).EncodeItem()
				r.Normal = append(r.Normal, stack{name, meta, 1})
			}
		case block.Fern, block.DoubleTallGrass, block.ShortGrass:
			set("grass", b.(world.Item))
		default:
			r.Normal = stacks(info.Drops(item.ToolNone{}, nil))
			r.Silk = stacks(info.Drops(item.ToolNone{}, silk))
			switch b.(type) {
			case block.CoalOre, block.DiamondOre, block.EmeraldOre, block.GoldOre, block.IronOre, block.NetherQuartzOre:
				r.Kind = "ore"
			case block.CopperOre:
				r.Kind = "copper"
			case block.NetherGoldOre:
				r.Kind = "gold"
			case block.LapisOre:
				r.Kind = "lapis"
			case block.Melon:
				r.Kind = "melon"
			case block.Glowstone:
				r.Kind = "glowstone"
			case block.RedstoneOre:
				r.Kind = "redstone"
			}
			if r.Kind != "" {
				r.Normal[0].Count = 1
			}
		}
		rules[hash] = r
	}
	if err := json.NewEncoder(os.Stdout).Encode(rules); err != nil {
		panic(err)
	}
}
