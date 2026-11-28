//! Descriptor-qualified HID Battery Strength Feature reads, following the
//! PowerDock design (MIT). No keyboard/mouse input reports or vendor commands.
use super::{BatteryReading, BatterySource, Device, DeviceKind};
use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver}}, time::{Duration, Instant}};
use windows::{
    core::{HSTRING, Owned, PCWSTR, RuntimeType},
    Devices::HumanInterfaceDevice::HidDevice,
    Foundation::{AsyncStatus, IAsyncOperation},
    Storage::{FileAccessMode, Streams::DataReader},
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
        Foundation::HANDLE,
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    },
};

struct Metadata { _file: Owned<HANDLE>, prepared: PHIDP_PREPARSED_DATA, caps: HIDP_CAPS }
impl Drop for Metadata { fn drop(&mut self) { unsafe { let _=HidD_FreePreparsedData(self.prepared); } } }
impl Metadata {
    fn open(path: &[u16]) -> Option<Self> {
        let file=unsafe { Owned::new(CreateFileW(PCWSTR(path.as_ptr()),0,FILE_SHARE_READ|FILE_SHARE_WRITE,None,OPEN_EXISTING,Default::default(),HANDLE::default()).ok()?) };
        let mut prepared=PHIDP_PREPARSED_DATA::default();
        if !unsafe { HidD_GetPreparsedData(*file,&mut prepared) }.as_bool() { return None; }
        let mut meta=Self{_file:file,prepared,caps:HIDP_CAPS::default()};
        (unsafe { HidP_GetCaps(meta.prepared,&mut meta.caps) }==HIDP_STATUS_SUCCESS).then_some(meta)
    }
    fn name(&self)->String {
        let mut text=[0u16;128];
        if unsafe { HidD_GetProductString(*self._file,text.as_mut_ptr().cast(),std::mem::size_of_val(&text) as u32) }.as_bool() {
            let end=text.iter().position(|c|*c==0).unwrap_or(text.len());
            let name=String::from_utf16_lossy(&text[..end]);
            if !name.trim().is_empty() { return format!("{} (HID)",name.trim()); }
        }
        "标准 HID 电池设备".into()
    }
    fn field(&self)->Option<Field> {
        let mut count=self.caps.NumberFeatureValueCaps;
        if !(1..=512).contains(&count) || !(2..=1024).contains(&self.caps.FeatureReportByteLength) { return None; }
        let mut caps=vec![HIDP_VALUE_CAPS::default();count as usize];
        if unsafe { HidP_GetValueCaps(HidP_Feature,caps.as_mut_ptr(),&mut count,self.prepared) }!=HIDP_STATUS_SUCCESS || count as usize>caps.len() { return None; }
        let mut fields=caps[..count as usize].iter().filter_map(|c|Field::from_cap(c,self.caps.FeatureReportByteLength));
        let field=fields.next()?;
        fields.next().is_none().then_some(field)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Field { id:u8, bytes:u16, link:u16 }
impl Field {
    fn from_cap(cap:&HIDP_VALUE_CAPS,bytes:u16)->Option<Self> {
        let usage=unsafe { if cap.IsRange.as_bool() {cap.Anonymous.Range.UsageMin<=0x20&&cap.Anonymous.Range.UsageMax>=0x20} else {cap.Anonymous.NotRange.Usage==0x20} };
        // Only a real 0..100 percentage is accepted. Ordinal ranges and
        // voltage fields remain unknown instead of being scaled into a guess.
        if cap.UsagePage!=6 || !usage || cap.BitField&3!=2 || !cap.IsAbsolute.as_bool()
            || cap.IsAlias.as_bool() || cap.ReportCount==0 || (!cap.IsRange.as_bool()&&cap.ReportCount!=1)
            || !(7..=32).contains(&cap.BitSize) || cap.LogicalMin!=0 || cap.LogicalMax!=100
            || !(2..=1024).contains(&bytes) { return None; }
        Some(Self{id:cap.ReportID,bytes,link:cap.LinkCollection})
    }
    fn decode(self,prepared:PHIDP_PREPARSED_DATA,report:&[u8])->Option<u8> {
        if report.len()!=self.bytes as usize || report.first().copied()!=Some(self.id) {return None;}
        let mut value=0;
        if unsafe {HidP_GetUsageValue(HidP_Feature,6,self.link,0x20,&mut value,prepared,report)}!=HIDP_STATUS_SUCCESS {return None;}
        (value<=100).then_some(value as u8)
    }
}

fn paths()->Option<Vec<Vec<u16>>> {
    for _ in 0..3 {
        let mut count=0;
        if unsafe {CM_Get_Device_Interface_List_SizeW(&mut count,&GUID_DEVINTERFACE_HID,PCWSTR::null(),CM_GET_DEVICE_INTERFACE_LIST_PRESENT)}!=CR_SUCCESS {return None;}
        if count>1_048_576 {return None;}
        let mut buf=vec![0;count as usize];
        match unsafe {CM_Get_Device_Interface_ListW(&GUID_DEVINTERFACE_HID,PCWSTR::null(),&mut buf,CM_GET_DEVICE_INTERFACE_LIST_PRESENT)} {
            CR_SUCCESS=>return Some(buf.split_inclusive(|c|*c==0).filter(|p|p.len()>1&&p.last()==Some(&0)).map(<[u16]>::to_vec).collect()),
            CR_BUFFER_SMALL=>continue,
            _=>return None,
        }
    }
    None
}

fn wait<T:RuntimeType+'static>(operation:windows::core::Result<IAsyncOperation<T>>,stop:&AtomicBool,deadline:Instant)->Option<T> {
    let op=operation.ok()?;
    loop {
        if stop.load(Ordering::Relaxed)||Instant::now()>=deadline {let _=op.Cancel();return None;}
        match op.Status().ok()? {
            AsyncStatus::Completed=>return op.GetResults().ok(),
            AsyncStatus::Started=>std::thread::sleep(Duration::from_millis(20)),
            _=>return None,
        }
    }
}
struct Opened(HidDevice);
impl Drop for Opened {fn drop(&mut self){let _=self.0.Close();}}

fn read(path:&[u16],meta:&Metadata,field:Field,stop:&AtomicBool)->Option<u8> {
    let deadline=Instant::now()+Duration::from_secs(2);
    let id=HSTRING::from_wide(&path[..path.len().saturating_sub(1)]).ok()?;
    let device=Opened(wait(HidDevice::FromIdAsync(&id,FileAccessMode::Read),stop,deadline)?);
    let report=wait(device.0.GetFeatureReportByIdAsync(field.id as u16),stop,deadline)?;
    if report.Id().ok()!=Some(field.id as u16) {return None;}
    let data=report.Data().ok()?;
    if data.Length().ok()!=Some(field.bytes as u32) {return None;}
    let mut bytes=vec![0;field.bytes as usize];
    DataReader::FromBuffer(&data).ok()?.ReadBytes(&mut bytes).ok()?;
    field.decode(meta.prepared,&bytes)
}

fn snapshot(stop:&AtomicBool)->Option<Vec<Device>> {
    let mut devices=Vec::new();
    let scan_deadline=Instant::now()+Duration::from_secs(15);
    for path in paths()? {
        if stop.load(Ordering::Relaxed)||Instant::now()>=scan_deadline {break;}
        let Some(meta)=Metadata::open(&path) else {continue;};
        let Some(field)=meta.field() else {continue;};
        let percent=read(&path,&meta,field,stop);
        let kind=match (meta.caps.UsagePage,meta.caps.Usage) {(1,2)=>DeviceKind::Mouse,(1,6|7)=>DeviceKind::Keyboard,(1,4|5|8)=>DeviceKind::Gamepad,_=>DeviceKind::Other};
        devices.push(Device{
            id:format!("hid-standard:{}",String::from_utf16_lossy(&path).to_ascii_uppercase()),
            name:meta.name(),kind,battery:percent,
            reading:percent.map(|p|BatteryReading::new(p,BatterySource::HidStandard,Instant::now(),None)),
            ..Default::default()
        });
    }
    Some(devices)
}

pub(super) fn spawn(stop:Arc<AtomicBool>)->Receiver<Vec<Device>> {
    let (tx,rx)=mpsc::sync_channel(1);
    let _=std::thread::Builder::new().name("daozai-standard-hid-battery".into()).spawn(move||{
        if unsafe {RoInitialize(RO_INIT_MULTITHREADED)}.is_err(){return;}
        while !stop.load(Ordering::Relaxed) {
            if let Some(devices)=snapshot(&stop) {if matches!(tx.try_send(devices),Err(mpsc::TrySendError::Disconnected(_))){break;}}
            for _ in 0..300 {if stop.load(Ordering::Relaxed){break;}std::thread::sleep(Duration::from_millis(200));}
        }
        unsafe {RoUninitialize();}
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_hid_requires_absolute_scalar_percent_feature() {
        let mut cap=HIDP_VALUE_CAPS::default();
        cap.UsagePage=6;cap.Anonymous.NotRange.Usage=0x20;cap.BitField=2;
        cap.IsAbsolute=true.into();cap.ReportCount=1;cap.BitSize=8;cap.LogicalMax=100;cap.ReportID=3;
        assert_eq!(Field::from_cap(&cap,8),Some(Field{id:3,bytes:8,link:0}));
        for max in [0,3,4,255] {cap.LogicalMax=max;assert!(Field::from_cap(&cap,8).is_none());}
        cap.LogicalMax=100;cap.ReportCount=2;assert!(Field::from_cap(&cap,8).is_none());
        cap.ReportCount=1;cap.BitField=0;assert!(Field::from_cap(&cap,8).is_none());
        cap.BitField=2;cap.UsagePage=1;assert!(Field::from_cap(&cap,8).is_none());
    }
}
