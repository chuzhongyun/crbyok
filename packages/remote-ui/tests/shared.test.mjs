import test from "node:test";
import assert from "node:assert/strict";
import {resolveModel, formatParamChip} from "../src/modelParams.ts";
import {canKeep,canUndo,reviewNote} from "../src/review.ts";
import {acceptView} from "../src/client.ts";

const model = {id:"m",clients:["cursor"],context_options:[{value:"1m",label:"1M"}], effort_options:[{value:"high",label:"High"}],default_effort:"high",supports_fast:true};
test("inherited model values are displayed without forcing a model",()=>{
  const { selected, options } = resolveModel([model],"cursor",{model_id:"m",model_params:{context:"1m",fast:true}},"",{});
  assert.equal(selected,undefined);
  assert.equal(formatParamChip(options,model),"1M · Fast");
});
test("a chosen model sends valid parameters only and preserves explicit false",()=>{
  const {options}=resolveModel([model],"cursor",null,"m",{context:"unknown",fast:false});
  assert.deepEqual(options,{effort:"high",fast:false});
  assert.equal(resolveModel([model],"other",null,"m",{}).selected,undefined);
});
test("readable current content permits keep, undo also requires a trustworthy original",()=>{
  const f={revision:"r",restorable:false,diff:""};
  assert.equal(canKeep([f]),true);
  assert.equal(canUndo([f]),false);
  assert.equal(reviewNote(f,{keepOnly:"keep"},false),"keep");
  assert.equal(canKeep([{...f,revision:""}]),false);
  assert.equal(canUndo([{...f,restorable:true}]),true);
  assert.equal(canUndo([]),false);
});
test("late snapshots cannot replace another view, connection or newer update",()=>{
  const v={session_id:"a",serial:2,connection_id:3,seq:10};
  for(const stale of [{session_id:"b"},{serial:1},{connection_id:4},{seq:9}])
    assert.equal(acceptView(v,{...v,...stale},3,"a",2),v);
  assert.equal(acceptView(null,v,3,"a",2),v);
});
