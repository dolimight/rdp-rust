import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync,verify } from 'node:crypto'
import {STABLE_ALIAS_ASSET,releaseFiles,resolve,seal} from './release.mjs'
import {renderWingetManifests} from './winget.mjs'

const nightly={prerelease:true,tag_name:'v0.1.2-nightly.20261215.2',published_at:'2026-12-15T14:00:00Z'}
const input={channel:'nightly',run:'10',scheduled:true,base:'0.1.1',head:'a'.repeat(40),commit:()=> 'b'.repeat(40),now:Date.parse('2026-12-15T20:00:00Z'),releases:[nightly]}
test('nightly advances from installed bootstrap and sorts by run',()=>{
  assert.equal(resolve({...input,releases:[]}).version,'0.1.2-nightly.20261215.10')
  assert.equal(resolve({...input,releases:[{tag_name:'v0.1.9'}]}).version,'0.1.10-nightly.20261215.10')
})
test('schedule respects both gates and manual bypass',()=>{
  assert.equal(resolve({...input,now:input.now-1}),null)
  assert.equal(resolve({...input,head:input.commit()}),null)
  assert.equal(resolve({...input,head:input.commit(),scheduled:false}).ref,input.commit())
})
test('stable promotes exact nightly commit, explicit tag uses tagged commit',()=>{
  assert.deepEqual(resolve({...input,channel:'stable'}),{ref:input.commit(),version:'0.1.2',channel:'stable'})
  assert.equal(resolve({...input,tag:'v0.1.3'}).ref,input.head)
  assert.throws(()=>resolve({...input,channel:'stable',releases:[]}))
  assert.throws(()=>resolve({...input,tag:'v1.0.0-preview'}))
})
test('signed envelope binds package bytes, track, version and notes',()=>{
  const pair=generateKeyPairSync('ed25519')
  const opts={version:'0.1.2',channel:'stable',notes:'Test',data:Buffer.from('installer'),commit:input.head,privateKey:pair.privateKey,publicKey:pair.publicKey.export({type:'spki',format:'der'}).subarray(-32)}
  const {json,signature,manifest}=seal(opts)
  assert.equal(manifest.size,9)
  assert(verify(null,json,pair.publicKey,signature))
  json[0]^=1
  assert(!verify(null,json,pair.publicKey,signature))
  assert.throws(()=>seal({...opts,publicKey:Buffer.alloc(32)}))
  assert.throws(()=>seal({...opts,channel:'nightly'}))
})
test('stable releases include the versionless setup alias',()=>{
  assert(releaseFiles('0.1.2','stable').includes(STABLE_ALIAS_ASSET))
  assert(!releaseFiles('0.1.2-nightly.20261215.2','nightly').includes(STABLE_ALIAS_ASSET))
})
test('winget generator produces valid multi-file manifests',()=>{
  const out = renderWingetManifests({version:'0.1.2',sha256:'ab'.repeat(32)})
  assert(out['dolimight.RDPRust.yaml'].includes('PackageVersion: 0.1.2'))
  assert(out['dolimight.RDPRust.installer.yaml'].includes('InstallerSha256: ' + 'AB'.repeat(32)))
  assert(out['dolimight.RDPRust.locale.en-US.yaml'].includes('PackageName: RDP Rust'))
  assert.throws(()=>renderWingetManifests({version:'0.1.2-nightly.1',sha256:'ab'.repeat(32)}))
})
