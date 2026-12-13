package main

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/df-mc/dragonfly/server/block"
	"github.com/df-mc/dragonfly/server/player/playerdb"
	"github.com/df-mc/dragonfly/server/world"
	"github.com/df-mc/dragonfly/server/world/mcdb"
	"github.com/google/uuid"
)

func check(err error) {
	if err != nil {
		panic(err)
	}
}

func main() {
	path := os.Args[1]
	id := uuid.MustParse(os.Args[2])
	w := world.New()
	defer w.Close()
	db, err := mcdb.Open(path)
	check(err)
	pos := world.ChunkPos{-3, 1}
	col, err := db.LoadColumn(pos, world.Overworld)
	check(err)
	if col.Chunk.Block(15, -64, 1, 0) != world.BlockRuntimeID(block.Stone{}) || col.Chunk.Biome(15, -64, 1) != 9 || len(col.BlockEntities) != 1 {
		panic(fmt.Sprintf("bad column: %d %d %d", col.Chunk.Block(15, -64, 1, 0), col.Chunk.Biome(15, -64, 1), len(col.BlockEntities)))
	}
	col.Chunk.SetBiome(15, -64, 1, 12)
	check(db.StoreColumn(pos, world.Overworld, col))
	check(db.Close())
	players, err := playerdb.NewProvider(filepath.Join(path, "players"))
	check(err)
	p, _, err := players.Load(id, func(world.Dimension) *world.World { return w })
	check(err)
	stack, err := p.Inventory.Item(0)
	check(err)
	if stack.Count() != 19 || p.Experience != 400 {
		panic(fmt.Sprintf("inventory %v XP %d", stack, p.Experience))
	}
	p.Experience++
	check(players.Save(id, p, w))
	check(players.Close())
}
