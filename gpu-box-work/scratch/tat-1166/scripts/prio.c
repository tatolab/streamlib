// Does this driver grant VK_QUEUE_GLOBAL_PRIORITY_HIGH to an ordinary process? Creates and destroys one device per priority.
#include <vulkan/vulkan.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int main(void){VkApplicationInfo a={VK_STRUCTURE_TYPE_APPLICATION_INFO};a.apiVersion=VK_API_VERSION_1_3;VkInstanceCreateInfo ic={VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};ic.pApplicationInfo=&a;VkInstance in;if(vkCreateInstance(&ic,0,&in))return 1;
VkPhysicalDevice p[8];uint32_t n=8;vkEnumeratePhysicalDevices(in,&n,p);printf("euid %d\n",geteuid());
for(uint32_t i=0;i<n;i++){VkPhysicalDeviceProperties pr;vkGetPhysicalDeviceProperties(p[i],&pr);if(pr.vendorID!=0x10de)continue;
uint32_t q=16;VkQueueFamilyGlobalPriorityPropertiesKHR g[16];VkQueueFamilyProperties2 f[16];for(int k=0;k<16;k++){memset(&g[k],0,sizeof g[k]);g[k].sType=VK_STRUCTURE_TYPE_QUEUE_FAMILY_GLOBAL_PRIORITY_PROPERTIES_KHR;memset(&f[k],0,sizeof f[k]);f[k].sType=VK_STRUCTURE_TYPE_QUEUE_FAMILY_PROPERTIES_2;f[k].pNext=&g[k];}
vkGetPhysicalDeviceQueueFamilyProperties2(p[i],&q,f);
for(uint32_t k=0;k<q;k++){printf("%s family %u flags 0x%x offers:",pr.deviceName,k,f[k].queueFamilyProperties.queueFlags);for(uint32_t j=0;j<g[k].priorityCount;j++)printf(" %d",g[k].priorities[j]);
int ps[]={256,512,1024};for(int z=0;z<3;z++){float one=1;VkDeviceQueueGlobalPriorityCreateInfoKHR gp={VK_STRUCTURE_TYPE_DEVICE_QUEUE_GLOBAL_PRIORITY_CREATE_INFO_KHR,0,ps[z]};VkDeviceQueueCreateInfo qc={VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,&gp,0,k,1,&one};const char*e[]={"VK_KHR_global_priority"};VkDeviceCreateInfo d={VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};d.queueCreateInfoCount=1;d.pQueueCreateInfos=&qc;d.enabledExtensionCount=1;d.ppEnabledExtensionNames=e;VkDevice dv;VkResult r=vkCreateDevice(p[i],&d,0,&dv);printf(" | %d -> VkResult %d",ps[z],r);if(!r)vkDestroyDevice(dv,0);}printf("\n");}}
return 0;}
