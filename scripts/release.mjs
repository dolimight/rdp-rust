import { createHash, createPrivateKey, createPublicKey, sign, verify } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { readFileSync, writeFileSync, appendFileSync, mkdirSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

const gh = (...args) => execFileSync('gh', args, { encoding: 'utf8', maxBuffer: 16 << 20 }).trim()
const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim()
const stable = /^v(\d+\.\d+\.\d+)$/
const nightly = /^v(\d+\.\d+\.\d+)-nightly\.\d{8}\.\d+$/
const sha = /^[0-9a-f]{40}$/
const digest = data => createHash('sha256').update(data).digest('hex')
const rootVersion = () => readFileSync('Cargo.toml', 'utf8').match(/^version = "([^"]+)"/m)[1]

export function resolve({ releases, base, head, run, now, channel, scheduled, tag, commit }) {
  if (!sha.test(head)) throw Error('Expected a full commit SHA')
  if (tag) {
    if (!stable.test(tag)) throw Error('Hotfix tags must be vX.Y.Z')
    return { channel: 'stable', version: tag.slice(1), ref: head }
  }
  const recent = releases.filter(r => !r.draft).sort((a,b) => Date.parse(b.published_at)-Date.parse(a.published_at))
  const preview = recent.find(r => r.prerelease && nightly.test(r.tag_name))
  const production = recent.find(r => !r.prerelease && stable.test(r.tag_name))
  if (channel === 'stable') {
    if (!preview) throw Error('Publish and test a nightly before promotion')
    return { channel, version: preview.tag_name.match(nightly)[1], ref: commit(preview.tag_name) }
  }
  if (channel !== 'nightly' || !/^[1-9]\d*$/.test(run)) throw Error('Invalid release parameters')
  if (scheduled && preview && (now - Date.parse(preview.published_at) < 21600000 || commit(preview.tag_name) === head)) return null
  {
    const [major,minor,patch] = (production ? production.tag_name.slice(1) : base).split('.').map(Number)
    const next = [major,minor,patch+1].join('.')
    if (base.localeCompare(next,'en',{numeric:true}) < 0) base = next
  }
  const date = new Date(now).toISOString().slice(0,10).replaceAll('-','')
  const prefix = base+'-nightly.'+date+'.'
  const previous = preview?.tag_name.startsWith('v'+prefix) ? Number(preview.tag_name.split('.').at(-1)) : 0
  return {channel, version: prefix+Math.max(Number(run),previous+1), ref: head}
}

export const STABLE_ALIAS_ASSET = 'rdp-rust-setup.exe'

export function releaseFiles(version, channel) {
  const versioned = 'rdp-rust-' + version + '-setup.exe'
  return channel === 'stable'
    ? [versioned, STABLE_ALIAS_ASSET, channel + '.json', channel + '.sig', 'SHA256SUMS']
    : [versioned, channel + '.json', channel + '.sig', 'SHA256SUMS']
}

export function seal({version, channel, commit, notes, data, privateKey, publicKey}) {
  if (!(channel==='stable' ? stable : nightly).test('v'+version) || !['stable','nightly'].includes(channel) || !sha.test(commit)) throw Error('Invalid release identity')
  if (data.length===0 || data.length>256*1024*1024) throw Error('Invalid package size')
  if (Buffer.byteLength(notes)>24000) throw Error('Release notes too long')
  const manifest = {schema:1, channel, version, target:'windows-x64', commit, notes,
    asset:'rdp-rust-'+version+'-setup.exe',size:data.length,sha256:digest(data)}
  const json = Buffer.from(JSON.stringify(manifest))
  const signature = sign(null,json,privateKey)
  const pub = createPublicKey(privateKey)
  if (!pub.export({type:'spki',format:'der'}).subarray(-32).equals(publicKey) || !verify(null,json,pub,signature)) throw Error('Signing key does not match the client')
  return {json,signature,manifest}
}

function main() {
  const env=process.env
  const [mode,version,channel] = process.argv.slice(2)
  if (mode==='prepare') {
    const releases=JSON.parse(gh('api','--paginate','--slurp','repos/{owner}/{repo}/releases?per_page=100')).flat()
    const commit=tag=>git('rev-list','-1',tag)
    const r=resolve({releases,base:rootVersion(),head:git('rev-parse','HEAD'),run:env.GITHUB_RUN_NUMBER,now:Date.now(),
      channel:env.CHANNEL||'nightly',scheduled:env.GITHUB_EVENT_NAME==='schedule',tag:env.GITHUB_REF_TYPE==='tag'?env.GITHUB_REF_NAME:null,commit})
    if (!r) return console.log('No nightly due')
    console.log('Selected', r.channel, r.version, r.ref)
    if (!sha.test(r.ref) || releases.some(x=>x.tag_name==='v'+r.version)) throw Error('Invalid commit or existing release')
    const prev=releases.filter(x=>!x.draft && (r.channel==='stable'?stable:nightly).test(x.tag_name)).sort((a,b)=>Date.parse(b.published_at)-Date.parse(a.published_at))[0]
    const notes=git('log','-20','--format=- %s',prev?prev.tag_name+'..'+r.ref:r.ref)
    writeFileSync('release-notes.txt', notes || 'Rebuild of '+r.ref.slice(0,8))
    for (const [k,v] of Object.entries(r)) appendFileSync(env.GITHUB_OUTPUT,k+'='+v+'\n')
  } else if (mode==='stamp') {
    if (!(stable.test('v'+version)||nightly.test('v'+version))) throw Error('Invalid version')
    const cargo=readFileSync('Cargo.toml','utf8')
    writeFileSync('Cargo.toml',cargo.replace(/^version = "[^"]+"/m,'version = "'+version+'"'))
    const lock=readFileSync('Cargo.lock','utf8')
    writeFileSync('Cargo.lock',lock.replace(/(name = "rdp-rust(?:-core)?"\r?\nversion = ")[^"]+"/g,(_,p)=>p+version+'"'))
  } else if (mode==='seal') {
    const data=readFileSync('target/installer/rdp-rust-'+version+'-setup.exe')
    const privateKey=createPrivateKey({key:Buffer.from(env.RDP_UPDATE_KEY||'','base64'),format:'der',type:'pkcs8'})
    delete env.RDP_UPDATE_KEY
    const publicKey=readFileSync('crates/app/src/updates/public.ed25519')
    const {json,signature,manifest}=seal({version,channel,data,privateKey,publicKey,commit:git('rev-parse','HEAD'),notes:readFileSync('release-notes.txt','utf8')})
    mkdirSync('target/publish',{recursive:true})
    const sums = channel==='stable'
      ? `${manifest.sha256}  ${manifest.asset}\n${manifest.sha256}  ${STABLE_ALIAS_ASSET}\n`
      : `${manifest.sha256}  ${manifest.asset}\n`
    const outputs = [
      [manifest.asset,data],
      ...(channel==='stable' ? [[STABLE_ALIAS_ASSET,data]] : []),
      [channel+'.json',json],
      [channel+'.sig',signature],
      ['SHA256SUMS',sums],
    ]
    for (const [name,body] of outputs) {
      writeFileSync('target/publish/'+name,body)
    }
  } else if (mode==='publish') {
    const tag='v'+version
    const files=releaseFiles(version, channel)
    gh('release','create',tag,'--draft','--target',git('rev-parse','HEAD'),'--title','RDP Rust '+version,'--notes-file','release-notes.txt',...files.map(f=>'target/publish/'+f))
    gh('release','download',tag,'--dir','target/verify')
    for(const f of files) if(!readFileSync('target/verify/'+f).equals(readFileSync('target/publish/'+f))) throw Error('Upload verification failed')
    gh('release','edit',tag,'--draft=false',channel==='nightly'?'--prerelease':'--latest',...(channel==='nightly'?['--latest=false']:[]))
  } else throw Error('Expected prepare, stamp, seal or publish')
}
if (process.argv[1] && import.meta.url===pathToFileURL(process.argv[1]).href) main()
