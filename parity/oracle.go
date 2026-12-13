package main

import (
	"encoding/binary"
	"encoding/json"
	"fmt"
	"hash/fnv"
	"io"
	"log/slog"
	"os"
	"sort"
	"strconv"
	"strings"

	"github.com/df-mc/dragonfly/server"
	"github.com/df-mc/dragonfly/server/block"
	"github.com/df-mc/dragonfly/server/block/cube"
	"github.com/df-mc/dragonfly/server/block/model"
	"github.com/df-mc/dragonfly/server/entity"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/item/creative"
	"github.com/df-mc/dragonfly/server/world"
	_ "github.com/df-mc/dragonfly/server/world/biome"
	"github.com/df-mc/dragonfly/server/world/chunk"
)

func save(file string, data any) {
	b, err := json.Marshal(data)
	if err != nil {
		panic(err)
	}
	if err = os.WriteFile(file, b, 0644); err != nil {
		panic(err)
	}
}

type uniformSource struct{ neighbour world.Block }

func (s uniformSource) Block(cube.Pos) world.Block { return s.neighbour }

type shape struct {
	Boxes       []any
	Kind        string
	Connections [3]uint8
}

func placementShape(b world.Block) *shape {
	bounds := b.Model().BBox(cube.Pos{}, uniformSource{block.Air{}})
	result := shape{Boxes: []any{}, Kind: "Static"}
	src := uniformSource{b}
	for i, test := range []func(cube.Pos, cube.Face, world.BlockSource) bool{
		(model.Thin{}).Connects, (model.Fence{Wood: true}).Connects, (model.Fence{}).Connects,
	} {
		for face := cube.FaceNorth; face <= cube.FaceEast; face++ {
			if test(cube.Pos{}, face, src) {
				result.Connections[i] |= 1 << (face - cube.FaceNorth)
			}
		}
	}
	if len(bounds) == 1 && bounds[0] == cube.Box(0, 0, 0, 1, 1, 1) && result.Connections == [3]uint8{15, 15, 15} {
		return nil
	}
	switch m := b.Model().(type) {
	case model.Thin:
		result.Kind = "Pane"
	case model.Fence:
		result.Kind = "Fence"
		if m.Wood {
			result.Kind = "WoodFence"
		}
	case model.Bamboo:
		result.Kind = "Bamboo"
		box := bounds[0]
		bounds[0] = cube.Box(0.5, 0, 0.5, 0.5+box.Width(), 1, 0.5+box.Width())
	}
	for _, box := range bounds {
		result.Boxes = append(result.Boxes, []any{box.Min(), box.Max()})
	}
	return &result
}

func export() {
	server.Config{DisableResourceBuilding: true, Log: slog.New(slog.NewTextHandler(io.Discard, nil))}.New()
	var items, cr, biomes, traits []any
	for _, i := range world.Items() {
		n, m := i.EncodeItem()
		items = append(items, []any{n, m, item.NewStack(i, 1).MaxCount()})
	}
	sort.Slice(items, func(i, j int) bool { return fmt.Sprint(items[i]) < fmt.Sprint(items[j]) })
	save("implemented_items.json", items)
	for _, i := range creative.Items() {
		n, m := i.Stack.Item().EncodeItem()
		cr = append(cr, []any{n, m, i.Group})
	}
	save("creative.json", cr)
	bs := world.Biomes()
	sort.Slice(bs, func(i, j int) bool { return bs[i].EncodeBiome() < bs[j].EncodeBiome() })
	for _, b := range bs {
		c := b.WaterColour()
		biomes = append(biomes, map[string]any{"name": b.String(), "id": b.EncodeBiome(), "temperature": b.Temperature(), "rainfall": b.Rainfall(), "scale": b.Scale(), "depth": b.Depth(), "colour": []int{int(c.A), int(c.R), int(c.G), int(c.B)}, "tags": append([]string{}, b.Tags()...)})
	}
	save("biomes.json", biomes)
	tools := []item.Tool{item.ToolNone{}}
	for _, tier := range item.ToolTiers() {
		tools = append(tools, item.Pickaxe{Tier: tier}, item.Axe{Tier: tier}, item.Shovel{Tier: tier}, item.Hoe{Tier: tier}, item.Sword{Tier: tier})
	}
	tools = append(tools, item.Shears{})
	br := world.DefaultBlockRegistry
	picks := map[uint32]any{}
	boxes := map[uint32]*shape{}
	for i, b := range br.Blocks() {
		id := uint32(i)
		hash, _ := br.RuntimeIDToHash(id)
		if shape := placementShape(b); shape != nil {
			boxes[hash] = shape
		}
		var picked world.Item
		if special, ok := b.(block.Pickable); ok {
			picked = special.Pick().Item()
		} else if it, ok := b.(world.Item); ok {
			picked, _ = world.ItemByName(it.EncodeItem())
		}
		if picked != nil {
			name, meta := picked.EncodeItem()
			picks[hash] = []any{name, meta}
		}
		hardness, blast := -1.0, 0.0
		var harvest, effective uint64
		if bb, ok := b.(block.Breakable); ok {
			bi := bb.BreakInfo()
			hardness, blast = bi.Hardness, bi.BlastResistance
			for index, t := range tools {
				if bi.Harvestable(t) {
					harvest |= 1 << index
				}
				if bi.Effective(t) {
					effective |= 1 << index
				}
			}
		}
		traits = append(traits, []any{hash, hardness, blast, harvest, effective, br.LightBlock(id), br.FilteringBlock(id), br.RandomTickBlock(id), br.LiquidBlock(id), br.LiquidDisplacingBlock(id), br.NBTBlock(id)})
	}
	save("traits.json", traits)
	save("picks.json", picks)
	save("collision.json", boxes)
}
func main() {
	args := strings.Split(os.Args[1], ":")
	if args[0] == "export" {
		export()
		return
	}
	br := world.DefaultBlockRegistry
	br.Finalize()
	h := fnv.New64a()
	switch args[0] {
	case "creative":
		server.Config{DisableResourceBuilding: true, Log: slog.New(slog.NewTextHandler(io.Discard, nil))}.New()
		for _, i := range creative.Items() {
			n, m := i.Stack.Item().EncodeItem()
			fmt.Fprintf(h, "%s:%d:%s\n", n, m, i.Group)
		}
	case "palette":
		for i, b := range br.Blocks() {
			n, _ := b.EncodeBlock()
			hash, _ := br.RuntimeIDToHash(uint32(i))
			fmt.Fprintf(h, "%d:%s:%d\n", i, n, hash)
		}
	case "xp":
		k, _ := strconv.Atoi(args[1])
		for v := k; v < k+1000; v++ {
			level, progress := entity.NewExperienceManager().Add(v)
			fmt.Fprintf(h, "%d:%.8f\n", level, progress)
		}
	case "chunk":
		d, _ := strconv.Atoi(args[1])
		dim, _ := world.DimensionByID(d)
		count, _ := strconv.Atoi(args[2])
		c := chunk.New(br, dim.Range())
		for i := 0; i < count; i++ {
			c.SetBlock(uint8(i>>8)&15, int16(i&15)+int16(dim.Range().Min()), uint8(i>>4)&15, 0, uint32(i+1))
		}
		c.SetBiome(0, int16(dim.Range().Min()), 0, 1)
		data := chunk.Encode(c, chunk.NetworkEncoding)
		for _, s := range data.SubChunks {
			h.Write(s)
		}
		h.Write(data.Biomes)
	case "tool":
		t, ok := world.ItemByName("minecraft:"+args[1], 0)
		if !ok {
			panic(args[1])
		}
		stack := item.NewStack(t, 1)
		for _, b := range br.Blocks() {
			binary.Write(h, binary.LittleEndian, int64(block.BreakDuration(b, stack, block.BreakContext{})))
		}
	case "mining":
		n, _ := strconv.Atoi(args[1])
		ctx := block.BreakContext{HasteLevel: n & 3, MiningFatigueLevel: (n >> 2) & 3, Airborne: n&16 != 0, Underwater: n&32 != 0}
		for _, b := range br.Blocks() {
			binary.Write(h, binary.LittleEndian, int64(block.BreakDuration(b, item.Stack{}, ctx)))
		}
	default:
		panic("unknown case")
	}
	fmt.Printf("%016x\n", h.Sum64())
}
