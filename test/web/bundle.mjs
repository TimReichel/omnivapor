// node bundle2.mjs <Quelle> <Ziel>: baut Oberfläche und Webteil wie ttc, ohne die Abhängigkeiten des Plugins zu installieren.
import {createRequire} from 'module';import fs from 'fs';
const {build}=createRequire('/tmp/sdk/x.js')('esbuild');
const [src,out]=process.argv.slice(2);const pj=JSON.parse(fs.readFileSync(src+'/plugin.json'));const n=JSON.stringify(pj.name);
const g={'react':'window.SP_REACT','react-dom':'window.SP_REACTDOM','react/jsx-runtime':'window.SP_JSX_FACTORY'};
fs.mkdirSync(out+'/.millennium/Dist',{recursive:true});
for(const [dir,file,client] of [['frontend','index',true],['webkit','webkit',false]]){
 if(!fs.existsSync(`${src}/${dir}/index.tsx`))continue;
 const r=await build({entryPoints:[`${src}/${dir}/index.tsx`],bundle:true,format:'iife',globalName:'millennium_main',write:false,charset:'utf8',
  tsconfigRaw:{compilerOptions:{jsx:'react',jsxFactory:'window.SP_REACT.createElement',jsxFragmentFactory:'window.SP_REACT.Fragment'}},plugins:[{name:'x',setup(b){
  b.onResolve({filter:/^(@steambrew\/(webkit|client)|react(-dom|\/jsx-runtime)?)$/},a=>({path:a.path,namespace:'g'}));
  b.onLoad({filter:/.*/,namespace:'g'},a=>({contents:g[a.path]?`module.exports=${g[a.path]}`:`const A=window.MILLENNIUM_API;module.exports={...A,callable:(r)=>A.callable(${n},r)}`}))}}]});
 fs.writeFileSync(`${out}/.millennium/Dist/${file}.js`,`const MILLENNIUM_IS_CLIENT_MODULE=${client};const pluginName=${n};
(window.PLUGIN_LIST||={})[pluginName]||={};window.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS||={};
let PluginEntryPointMain=function(){${r.outputFiles[0].text}
return millennium_main};
(async()=>{const m=PluginEntryPointMain();Object.assign(window.PLUGIN_LIST[pluginName],{...m,__millennium_internal_plugin_name_do_not_use_or_change__:pluginName});const p=await m.default();
if(p&&p.content!==undefined&&p.icon!==undefined)window.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS[pluginName]=p;
if(MILLENNIUM_IS_CLIENT_MODULE)MILLENNIUM_BACKEND_IPC.postMessage(1,{pluginName})})();\n`);
}
fs.copyFileSync(src+'/plugin.json',out+'/plugin.json');fs.cpSync(src+'/'+(pj.backend??'backend'),out+'/'+(pj.backend??'backend'),{recursive:true});
