use crate::winutil::{running_process_names,to_wide};
use windows_sys::Win32::System::Registry::*;
use std::ptr::{null_mut,null};

fn read(root:HKEY,path:&str,key:&str)->Option<String>{
    let mut buf=[0u16;1024];
    let mut len=2048;
    let mut typ=0;
    let code=unsafe{RegGetValueW(root,to_wide(path).as_ptr(),to_wide(key).as_ptr(),RRF_RT_REG_SZ|RRF_RT_REG_DWORD,&mut typ,buf.as_mut_ptr().cast(),&mut len)};
    if code!=0{return None}
    if typ==REG_DWORD{return Some((buf[0] as u32+((buf[1] as u32)<<16)).to_string())}
    Some(String::from_utf16_lossy(&buf[..buf.iter().position(|c|*c==0).unwrap_or(buf.len())]))
}
fn installed()->String {
    let mut names=String::new();
    for root in [HKEY_LOCAL_MACHINE,HKEY_CURRENT_USER] {
        for path in [r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"]{
            unsafe{
                let mut k=null_mut();
                if RegOpenKeyExW(root,to_wide(path).as_ptr(),0,KEY_READ,&mut k)!=0{continue}
                for i in 0..8192{
                    let mut name=[0u16;512];let mut n=512;
                    if RegEnumKeyExW(k,i,name.as_mut_ptr(),&mut n,null(),null_mut(),null_mut(),null_mut())!=0{break}
                    if let Some(s)=read(k,&String::from_utf16_lossy(&name[..n as usize]),"DisplayName"){names.push_str(&s);names.push('\n');}
                }
                RegCloseKey(k);
            }
        }
    }
    names.to_lowercase()
}
pub fn scan(endpoints:&str)->Vec<String>{
    let apps=installed();
    let running=running_process_names().unwrap_or_default().into_iter().collect::<Vec<_>>().join("\n");
    let mut found=Vec::new();
    for (label,keys) in [
        ("SteelSeries GG / Sonar","steelseries gg|steelseriesgg|steelseries sonar|steelseriesengine|steelseriesprism|steelseriessonar"),
        ("Equalizer APO","equalizer apo|equalizerapo"),
        ("Peace","peace equalizer|peace.exe|peace setup|peace 1."),
        ("FxSound","fxsound|dfx audio"),("Voicemeeter","voicemeeter"),
        ("Dolby","dolby"),("DTS","dts sound|dts:x|dts audio|dts headphone|dtsapo"),
        ("Nahimic","nahimic|a-volute"),("Sonic Studio","sonic studio|sonicstudio"),
        ("THX / Razer","razer synapse|razerappengine|thx spatial|razersynapse|7.1 surround"),
        ("Logitech G HUB","lghub|logitech g hub"),("Corsair iCUE","icue"),
        ("Creative / Sound Blaster","sound blaster|creative app|soundblaster"),
        ("Waves MaxxAudio","maxxaudio|wavesaudio|waves audio"),
        ("NVIDIA Broadcast","nvidia broadcast"),("Elgato Wave Link","wave link|wavelink"),
        ("Boom 3D","boom 3d|boom3d"),("Windows audio tools","eartrumpet|soundlock|sound lock"),
        ("Previous audio controller","stepsound.exe|stepsoundlocal.exe|stepsound local"),
        ("Audio routing tools","vb-audio|virtual audio cable|virtual cable|audio repeater|virtual mixer"),
        ("Vendor effects","realtek audio console|realtek audio control|b&o audio|bang & olufsen|sonic radar|audeze hq|hyperx ngenuity|steelseries engine|lenovo vantage audio|forte audio|equalizerpro|sonic suite")
    ] {
        let mut evidence=Vec::new();
        for (kind,hay) in [("installed",apps.as_str()),("running",running.as_str()),("endpoint",endpoints)]{
            if keys.split('|').any(|k|hay.contains(k)){evidence.push(kind)}
        }
        if label=="Peace" || label=="Equalizer APO" {
            let file=if label=="Peace" {r"EqualizerAPO\config\Peace.exe"}else{r"EqualizerAPO\Configurator.exe"};
            if std::env::var_os("ProgramFiles").is_some_and(|p|std::path::PathBuf::from(p).join(file).exists()){evidence.push("files found")}
        }
        if !evidence.is_empty(){found.push(format!("{} ({})",label,evidence.join(", ")))}
    }
    found
}
pub fn hardware(id:&str)->(String,String){
    let key=format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{}\Properties",id.rsplit('.').next().unwrap_or(""));
    let get=|k|read(HKEY_LOCAL_MACHINE,&key,k).unwrap_or_default();
    (get("{b3f8fa53-0004-438e-9003-51a46e139bfc},2").to_uppercase(),get("{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},0"))
}
pub fn classify(name:&str,bus:&str,form:&str)->&'static str{
    classify_endpoint(name,bus,form,false)
}
pub fn allowed_source(name:&str,bus:&str,form:&str)->bool {
    matches!(classify_endpoint(name,bus,form,true),"display"|"jack")
}
fn classify_endpoint(name:&str,bus:&str,form:&str,source:bool)->&'static str{
    let n=name.to_lowercase();
    let any=|keys:&str|keys.split('|').any(|k|n.contains(k));
    if any("hands-free|hands free|ag audio|telephony|microphone"){return "blocked"}
    if any("sonar - gaming|cable input|cable-a input|cable-b input|virtual audio cable|vb-audio cable"){return "blocked"}
    if any("sonar|virtual|voicemeeter|fxsound|broadcast|wave link|steam streaming|remote audio|thx spatial|sonic studio|audio relay|screen share|spatial sound"){return "blocked"}
    let canonical=bus.to_ascii_uppercase();
    let bus=canonical.as_str();
    let bus=bus.strip_prefix("{1}.").unwrap_or(bus);
    if !["USB","HDAUDIO","INTELAUDIO","BTHENUM","BTHLEDEVICE","BTHA2DP","PCI","ACPI","BTHLE","BTHPORT","BTHA2DPSINK","USB4","BTHLEAUDIO"].iter().any(|x|bus.starts_with(&format!("{}\\",x))){return "blocked"}
    if source && (form=="8" || any("hdmi|display audio")){return "display"}
    if matches!(form,"8"|"6"|"7") || any("hdmi|display audio|digital output|s/pdif|spdif"){return "blocked"}
    if matches!(form,"3"|"5") || any("headphones|headset|earphone|earbuds|kopfhörer|casque|auriculares"){return "phones"}
    if matches!(form,"1"|"2") && !any("monitor|display") {return "jack"}
    "blocked"
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn routes(){
 for (name,bus,f,k) in [
 ("Headphones (USB DAC)",r"{1}.USB\VID_123","3","phones"),
 ("Headset (SteelSeries Arctis)",r"USB\VID","5","phones"),
 ("Sonar - Gaming",r"ROOT\MEDIA","1","blocked"),
 ("Headphones",r"ROOT\MEDIA","3","blocked"),
 ("FxSound Speakers",r"USB\x","1","blocked"),
 ("Realtek Speakers",r"HDAUDIO\x","1","jack"),
 ("HDMI",r"HDAUDIO\x","8","blocked"),
 ("Hands-Free AG Audio",r"BTHENUM\x","5","blocked"),
 ("Stereo",r"bthenum\stereo","3","phones"),
 ("Casque",r"BTHLEAUDIO\stereo","5","phones"),
 ("Headphones",r"BTHHFENUM\voice","5","blocked"),
 ("Line Out",r"PCI\audio","2","jack"),
 ("Headphones",r"SWD\virtual","3","blocked"),
 ("Headphones",r"ROOT\fake","3","blocked"),
 ("Unknown", "", "3","blocked")] {assert_eq!(classify(name,bus,f),k);}
 }
}

#[test]
fn secondary_outputs_require_physical_hardware(){
 assert!(allowed_source("HDMI",r"HDAUDIO\GPU","8"));
 assert!(!allowed_source("Sonar Gaming",r"HDAUDIO\GPU","8"));
 assert!(!allowed_source("HDMI",r"ROOT\virtual","8"));
 assert!(!allowed_source("Headphones",r"USB\DAC","3"));
}
